use super::Incomplete;
use super::here_doc::CompactClose;
use super::{CaseEnd, Error, Reader, Target, ansi, here_doc};
use crate::word::{Part, Word, WordBuilder, is_identifier, name_chars_len, valid_tilde_user};
use std::str::Chars;

#[derive(Debug, Clone)]
pub(super) struct LexWord {
    pub(super) word: Word,
    pub(super) protected: bool,
    pub(super) assignment: Option<std::num::NonZeroUsize>,
}

/// Source span of a here-document body. `closing` holds the delimiter line
/// a body that reached end of input lacks, so a definition's text can be
/// completed.
#[derive(Clone)]
pub(super) struct HereExtent {
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) closing: Option<Box<str>>,
}

#[derive(Clone)]
pub(super) enum Token {
    Reserved(&'static str),
    TimeUtility,
    Word(LexWord),
    HereBody(String, HereExtent),
    ArrayStart,
    LeftParen,
    RightParen,
    Arithmetic(String),
    DescriptorName(String),
    Redirect(i32, Target),
    BothRedirect(Target),
    Background,
    PipeBoth,
    Pipe,
    And,
    Or,
    End,
    EndArm(CaseEnd),
    Newline,
}

impl Token {
    pub(super) fn preserve_layout(&self) -> bool {
        matches!(self, Token::ArrayStart | Token::EndArm(_))
            || matches!(self.keyword(), Some("case" | "[["))
    }

    pub(super) fn keyword(&self) -> Option<&str> {
        match self {
            Self::Reserved(s) => Some(s),
            Self::Word(w) if !w.protected => w.word.as_literal(),
            _ => None,
        }
    }

    // The grammar may use the same spelling as an argument or a word operand.
    pub(super) fn into_operand(self) -> Self {
        match self {
            Self::TimeUtility => Self::Word(LexWord {
                word: Word::Literal("time".into()),
                protected: true,
                assignment: None,
            }),
            Self::Reserved(s) => Self::Word(LexWord {
                word: Word::Literal(s.into()),
                protected: false,
                assignment: None,
            }),
            other => other,
        }
    }
}

trait Cursor {
    fn peek(&self) -> Option<char>;
    fn advance_bytes(&mut self, bytes: usize);
    fn consume(&mut self, prefix: &str) -> bool;
}

impl Cursor for Chars<'_> {
    fn peek(&self) -> Option<char> {
        self.clone().next()
    }
    fn advance_bytes(&mut self, bytes: usize) {
        *self = self.as_str()[bytes..].chars();
    }
    fn consume(&mut self, prefix: &str) -> bool {
        if let Some(rest) = self.as_str().strip_prefix(prefix) {
            *self = rest.chars();
            true
        } else {
            false
        }
    }
}

pub(super) fn descriptor(s: &str) -> Result<i32, Error> {
    if s.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return s
            .parse()
            .map_err(|_| Error::Invalid("invalid file descriptor"));
    }
    Err(Error::Invalid("invalid file descriptor"))
}

fn redirect(chars: &mut Chars<'_>, op: char, fd: i32) -> Result<Token, Error> {
    let target = match (op, chars.peek()) {
        ('<', Some('<')) => return Err(Error::Invalid("unsupported redirection")),
        ('<', Some('>')) => {
            chars.next();
            Target::ReadWrite
        }
        ('>', Some('|')) => {
            chars.next();
            Target::Clobber
        }
        (_, Some('&')) => {
            chars.next();
            if op == '>' && fd == 1 {
                Target::OutputWord
            } else {
                Target::Duplicate
            }
        }
        ('>', Some('>')) => {
            chars.next();
            Target::Append
        }
        ('>', _) => Target::Write,
        _ => Target::Read,
    };
    Ok(Token::Redirect(fd, target))
}

fn bad_substitution<'a>(
    content: &'a str,
    chars: &mut Chars<'a>,
    word: &mut WordBuilder,
    quoted: bool,
) -> Result<(), Error> {
    *chars = content.chars();
    // Scan through the matching brace, including nested expansions and quotes.
    // Bash diagnoses the substitution only when this word is actually expanded.
    alternative_word(chars, quoted)?;
    let end = content.len() - chars.as_str().len();
    word.part(Part::BadSubstitution(format!("${{{}", &content[..end])));
    Ok(())
}

// Preserve physical offsets and leave a trailing continuation for the input reader.
pub(super) fn joined(source: &str) -> &str {
    if !source.starts_with('\\') {
        return source;
    }
    let next = source.trim_start_matches("\\\n");
    if next.is_empty() { source } else { next }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ParameterQuoting {
    Unquoted,
    DoubleQuoted,
    HereDocument,
}

impl ParameterQuoting {
    fn for_word(quoted: bool) -> Self {
        if quoted {
            Self::DoubleQuoted
        } else {
            Self::Unquoted
        }
    }
}

pub(super) fn dollar(
    chars: &mut Chars<'_>,
    word: &mut WordBuilder,
    quoted: bool,
) -> Result<(), Error> {
    dollar_word(
        chars,
        word,
        quoted,
        false,
        ParameterQuoting::for_word(quoted),
    )
}

pub(super) fn dollar_heredoc(chars: &mut Chars<'_>, word: &mut WordBuilder) -> Result<(), Error> {
    dollar_word(chars, word, true, false, ParameterQuoting::HereDocument)
}

fn dollar_word(
    chars: &mut Chars<'_>,
    word: &mut WordBuilder,
    quoted: bool,
    assignment: bool,
    quoting: ParameterQuoting,
) -> Result<(), Error> {
    *chars = joined(chars.as_str()).chars();
    let rest = chars.as_str();
    // Only the structural prefix needs joining. Quotes, expansions and here-doc
    // bodies in the suffix are read in their own lexical context.
    if rest.starts_with('{') {
        let structural = |b: u8| b.is_ascii_alphanumeric() || b"_#{!:+-=?%/^,~@*".contains(&b);
        let mut end = rest.bytes().take_while(|&b| structural(b)).count();
        // We already found the whole name in a simple ${identifier}.
        if let Some(tail) = rest[end..].strip_prefix('}')
            && is_identifier(&rest[1..end])
        {
            super::check_expansion_stack()?;
            word.part(Part::Parameter {
                name: parameter_name(&rest[1..end]),
                quoted,
            });
            *chars = tail.chars();
            return Ok(());
        }
        if rest[end..].starts_with("\\\n") {
            while let Some(after) = rest[end..].strip_prefix("\\\n") {
                end += 2 + after.bytes().take_while(|&b| structural(b)).count();
            }
            let prefix = &rest[..end];
            let mut input = prefix.replace("\\\n", "");
            let boundary = input.len();
            let suffix = &rest[end..];
            if input == "{" && starts_braced_command(suffix) {
                let mut cursor = suffix.chars();
                braced_command_substitution(&mut cursor, word, quoted)?;
                *chars = cursor;
                return Ok(());
            }
            // A plain operand such as $fallback cannot hide a closing
            // brace. Join only this expansion, not the rest of the file.
            // Nested substitutions and quotes still need the source map.
            let plain = suffix
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$'))
                .count();
            if suffix[plain..].starts_with('}') {
                input.push_str(&suffix[..=plain]);
                let mut cursor = input.chars();
                dollar_word(&mut cursor, word, quoted, assignment, quoting)?;
                let consumed = input.len() - cursor.as_str().len();
                let physical = if consumed > boundary {
                    end + (consumed - boundary)
                } else {
                    let mut tail = prefix;
                    for _ in 0..consumed {
                        tail = &tail.trim_start_matches("\\\n")[1..];
                    }
                    end - tail.len()
                };
                *chars = rest[physical..].chars();
                return Ok(());
            }
            input.push_str(suffix);
            let mut cursor = input.chars();
            let result = super::with_source_alias(&input[boundary..], suffix, || {
                here_doc::with_remapped(&input[boundary..], suffix, || {
                    dollar_word(&mut cursor, word, quoted, assignment, quoting)
                })
            });
            result?;
            let consumed = input.len() - cursor.as_str().len();
            let physical = if consumed >= boundary {
                end + consumed - boundary
            } else {
                let mut tail = prefix;
                for _ in 0..consumed {
                    tail = &tail.trim_start_matches("\\\n")[1..];
                }
                end - tail.len()
            };
            *chars = rest[physical..].chars();
            return Ok(());
        }
    }
    let name = match chars.peek() {
        Some('{') => return braced_parameter(chars, word, quoted, assignment, quoting),
        Some('a'..='z' | 'A'..='Z' | '_') => {
            let end = name_chars_len(rest);
            let mut tail = &rest[end..];
            if tail.starts_with("\\\n") {
                let mut name = rest[..end].to_owned();
                while let Some(next) = tail.strip_prefix("\\\n") {
                    // The input reader must see a trailing continuation so it
                    // can fetch more bytes before deciding where the name ends.
                    if next.is_empty() {
                        break;
                    }
                    let size = name_chars_len(next);
                    name.push_str(&next[..size]);
                    tail = &next[size..];
                }
                *chars = tail.chars();
                word.part(Part::Parameter {
                    name: name.into(),
                    quoted,
                });
                return Ok(());
            }
            *chars = tail.chars();
            &rest[..end]
        }
        Some('0'..='9' | '@' | '*' | '?' | '$' | '#' | '!' | '-') => {
            chars.next();
            &rest[..1]
        }
        Some('[') => {
            let length = super::modifier::index_end(rest)?;
            let expression = std::rc::Rc::new(rest[1..length - 1].to_owned().into());
            *chars = rest[length..].chars();
            word.part(Part::Arithmetic { expression, quoted });
            return Ok(());
        }
        Some('(') => {
            if let Some(after) = joined(&rest[1..]).strip_prefix('(') {
                *chars = after.chars();
                match arithmetic_source(chars) {
                    Ok(expression) => {
                        word.part(Part::Arithmetic {
                            expression: std::rc::Rc::new(expression.into()),
                            quoted,
                        });
                        return Ok(());
                    }
                    Err(Error::ArithmeticClose) => {}
                    Err(error) => return Err(error),
                }
            }
            // Arithmetic lookahead may already have advanced the cursor.
            *chars = rest[1..].chars();
            let body = command_substitution(chars, quoted)?;
            word.part(Part::Substitution { body, quoted });
            return Ok(());
        }
        Some('\'') if !quoted => {
            chars.next();
            word.literal(&ansi::quoted(chars)?);
            return Ok(());
        }
        Some('"') if !quoted => {
            chars.next();
            self::quoted(chars, '"', word)?;
            return Ok(());
        }
        _ => {
            word.push('$');
            return Ok(());
        }
    };
    word.part(Part::Parameter {
        name: parameter_name(name),
        quoted,
    });
    Ok(())
}

pub(super) fn starts_braced_command(content: &str) -> bool {
    content.starts_with([' ', '\t', '\n', '|'])
}

fn braced_command_substitution(
    chars: &mut Chars<'_>,
    word: &mut WordBuilder,
    quoted: bool,
) -> Result<(), Error> {
    let content = chars.as_str();
    let reply = content.starts_with('|');
    let nested = if reply { &content[1..] } else { content };
    let prior = here_doc::outer_reads();
    let (body, after) = substitution_body(nested, true)?;
    let source = &nested[..nested.len() - after.len() - 1];
    let outer_document = here_doc::outer_reads() != prior;
    let replay = outer_document
        .then(|| here_doc::complete_source(nested, source))
        .flatten();
    word.part(Part::CurrentSubstitution {
        body: super::SubstitutionBody::new(
            body,
            replay.as_deref().unwrap_or(source),
            super::source_line(nested),
            outer_document && replay.is_none(),
        ),
        quoted,
        reply,
    });
    *chars = after.chars();
    Ok(())
}

fn braced_parameter<'a>(
    chars: &mut Chars<'a>,
    word: &mut WordBuilder,
    quoted: bool,
    assignment: bool,
    quoting: ParameterQuoting,
) -> Result<(), Error> {
    super::check_expansion_stack()?;
    chars.next();
    let content = chars.as_str();
    if starts_braced_command(content) {
        return braced_command_substitution(chars, word, quoted);
    }
    let len = match content.as_bytes().first() {
        Some(&byte) if crate::word::is_name_start(byte) => name_chars_len(content),
        Some(b'0'..=b'9') => content.bytes().take_while(|b| b.is_ascii_digit()).count(),
        Some(b'@' | b'*' | b'?' | b'$' | b'#' | b'!' | b'-') => 1,
        None => {
            return Err(Error::incomplete_message(
                "unterminated parameter expansion",
            ));
        }
        _ => return bad_substitution(content, chars, word, quoted),
    };
    let prefixed = content.starts_with(['#', '!'])
        && content
            .as_bytes()
            .get(1)
            .copied()
            .is_some_and(crate::word::is_name_start);
    let len = if content.starts_with(['#', '!'])
        && content.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
    {
        1 + content[1..].bytes().take_while(u8::is_ascii_digit).count()
    } else if (content.starts_with('#')
        || content.starts_with('!')
            && (matches!(content.as_bytes().get(1), Some(b'*' | b'@'))
                || !super::READ_OPTIONS.get().posix
                    && matches!(content.as_bytes().get(1), Some(b'?' | b'#'))))
        && (content.as_bytes().get(2) == Some(&b'}')
            || content.starts_with("!*")
            || content.starts_with("!@")
            || !super::READ_OPTIONS.get().posix && content.starts_with("!#"))
        && matches!(
            content.as_bytes().get(1),
            Some(b'@' | b'*' | b'-' | b'#' | b'?' | b'$' | b'!')
        )
    {
        2
    } else if prefixed {
        1 + name_chars_len(&content[1..])
    } else {
        len
    };
    let ident_base = content
        .as_bytes()
        .first()
        .copied()
        .is_some_and(crate::word::is_name_start)
        || prefixed;
    let len = if ident_base && content[len..].starts_with('[') {
        len + super::modifier::index_end(&content[len..])?
    } else {
        len
    };
    let head = &content[..len];
    // Here-documents recognize quoted names inside pattern and replacement
    // operands. Their outer names and default-value operands stay literal.
    let pattern_quotes = quoting != ParameterQuoting::Unquoted;
    let quote_at = if content.starts_with("$'") { 0 } else { len };
    let decoded_name;
    let name = if quoting == ParameterQuoting::DoubleQuoted
        && content[quote_at..].starts_with("$'")
        && super::READ_OPTIONS.get().extquote
        && !super::READ_OPTIONS.get().posix
        && (quote_at == 0 || is_identifier(head))
    {
        let mut tail = &content[quote_at..];
        let mut decoded = content[..quote_at].to_owned();
        while let Some(after) = tail.strip_prefix("$'") {
            let mut cursor = after.chars();
            decoded.push_str(&ansi::quoted_fragment(&mut cursor)?);
            let suffix = cursor.as_str();
            let size = name_chars_len(suffix);
            decoded.push_str(&suffix[..size]);
            tail = &suffix[size..];
        }
        if !is_identifier(&decoded) {
            return bad_substitution(content, chars, word, quoted);
        }
        if tail.starts_with('[') {
            let size = super::modifier::index_end(tail)?;
            decoded.push_str(&tail[..size]);
            tail = &tail[size..];
        }
        decoded_name = decoded;
        *chars = tail.chars();
        decoded_name.as_str()
    } else {
        *chars = content[len..].chars();
        head
    };
    if chars.consume("}") {
        word.part(Part::Parameter {
            name: parameter_name(name),
            quoted,
        });
        return Ok(());
    }
    {
        if name.starts_with('#') && (name.len() > 1 || content.as_bytes().get(2) == Some(&b'}')) {
            return bad_substitution(content, chars, word, quoted);
        }
        if let Some(prefix) = name.strip_prefix('!').filter(|p| super::is_identifier(p))
            && let [op @ (b'@' | b'*'), b'}', ..] = chars.as_str().as_bytes()
        {
            word.part(Part::PrefixNames {
                prefix: prefix.into(),
                at: *op == b'@',
                quoted,
            });
            chars.advance_bytes(2);
            return Ok(());
        }
        if chars.as_str().starts_with('/') {
            chars.next();
            let mode = match chars.peek() {
                Some('/') => crate::word::ReplaceMode::All,
                Some('#') => crate::word::ReplaceMode::Prefix,
                Some('%') => crate::word::ReplaceMode::Suffix,
                _ => crate::word::ReplaceMode::First,
            };
            if mode != crate::word::ReplaceMode::First {
                chars.next();
            }
            let (pattern, separator) = parameter_word(
                chars,
                OperandMode::Pattern {
                    global: mode == crate::word::ReplaceMode::All,
                },
                pattern_quotes,
            )?;
            let replacement = if separator == '/' {
                parameter_word(chars, OperandMode::Plain, pattern_quotes)?.0
            } else {
                Word::Literal(String::new())
            };
            word.part(Part::Modify(Box::new(crate::word::ModifyPart {
                name: parameter_name(name),
                operation: crate::word::Modification::Replace {
                    pattern,
                    replacement,
                    mode,
                },
                quoted,
            })));
            return Ok(());
        }
        if let [
            b'@',
            op @ (b'U' | b'u' | b'L' | b'Q' | b'E' | b'a' | b'A' | b'K' | b'k'),
            b'}',
            ..,
        ] = chars.as_str().as_bytes()
        {
            let op = *op;
            chars.advance_bytes(3);
            let operation = match op {
                b'a' => crate::word::Modification::Attributes,
                b'Q' => crate::word::Modification::Quote,
                b'A' => crate::word::Modification::Assignment,
                b'K' | b'k' => crate::word::Modification::Pairs {
                    separate: op == b'k',
                },
                b'E' => crate::word::Modification::Escapes,
                _ => crate::word::Modification::Case {
                    direction: if op == b'L' {
                        crate::pattern::CaseDirection::Lower
                    } else {
                        crate::pattern::CaseDirection::Upper
                    },
                    all: op != b'u',
                    pattern: crate::word::Word::Literal(String::new()),
                },
            };
            word.part(Part::Modify(Box::new(crate::word::ModifyPart {
                name: parameter_name(name),
                operation,
                quoted,
            })));
            return Ok(());
        }
        if chars.as_str().starts_with("@P}") {
            chars.advance_bytes(3);
            word.part(Part::Modify(Box::new(crate::word::ModifyPart {
                name: parameter_name(name),
                operation: crate::word::Modification::Prompt,
                quoted,
            })));
            return Ok(());
        }
        if chars.as_str().starts_with(':') && !chars.as_str()[1..].starts_with(['-', '+', '=', '?'])
        {
            chars.next();
            if let Some(tail) = chars.as_str().strip_prefix('}') {
                *chars = tail.chars();
                word.part(Part::BadSubstitution(format!("${{{name}:}}")));
                return Ok(());
            }
            let (offset, length) = super::modifier::slice(chars)?;
            word.part(Part::Modify(Box::new(crate::word::ModifyPart {
                name: parameter_name(name),
                operation: crate::word::Modification::Slice { offset, length },
                quoted,
            })));
            return Ok(());
        }
        if let Some(op @ ('^' | ',' | '~')) = chars.peek() {
            chars.next();
            let all = chars.as_str().starts_with(op);
            if all {
                chars.next();
            }
            let pattern = parameter_word(chars, OperandMode::Plain, pattern_quotes)?.0;
            word.part(Part::Modify(Box::new(crate::word::ModifyPart {
                name: parameter_name(name),
                operation: crate::word::Modification::Case {
                    direction: match op {
                        '^' => crate::pattern::CaseDirection::Upper,
                        '~' => crate::pattern::CaseDirection::Toggle,
                        _ => crate::pattern::CaseDirection::Lower,
                    },
                    all,
                    pattern,
                },
                quoted,
            })));
            return Ok(());
        }
        if let Some(op @ ('%' | '#')) = chars.peek() {
            chars.next();
            let longest = chars.as_str().starts_with(op);
            if longest {
                chars.next();
            }
            let pattern = parameter_word(chars, OperandMode::Plain, pattern_quotes)?.0;
            word.part(Part::Trim(Box::new(crate::word::TrimPart {
                name: parameter_name(name),
                pattern,
                prefix: op == '#',
                longest,
                quoted,
            })));
            return Ok(());
        }
        if chars.as_str().starts_with('@') {
            alternative_word(chars, quoted)?;
            let end = content.len() - chars.as_str().len();
            word.part(Part::Modify(Box::new(crate::word::ModifyPart {
                name: parameter_name(name),
                operation: crate::word::Modification::InvalidTransform(format!(
                    "${{{}",
                    &content[..end]
                )),
                quoted,
            })));
            return Ok(());
        }
        let check_empty = chars.as_str().starts_with(':');
        if check_empty {
            chars.next();
        }
        let op = match chars.next() {
            Some('+') => crate::word::Alternative::Alternate,
            Some('-') => crate::word::Alternative::Default,
            Some('=') => crate::word::Alternative::Assign,
            Some('?') => crate::word::Alternative::Error,
            None => {
                return Err(Error::incomplete_message(
                    "unterminated parameter expansion",
                ));
            }
            _ => return bad_substitution(content, chars, word, quoted),
        };
        let supplied = !chars.as_str().starts_with('}');
        let (alternative, _) = parameter_word(
            chars,
            OperandMode::Alternative { quoted, assignment },
            quoting == ParameterQuoting::DoubleQuoted,
        )?;
        word.part(Part::Alternative(Box::new(crate::word::AlternativePart {
            name: parameter_name(name),
            check_empty,
            op,
            supplied,
            word: alternative,
            quoted,
        })));
        Ok(())
    }
}

pub(super) fn backquote(
    chars: &mut Chars<'_>,
    word: &mut WordBuilder,
    quoted: bool,
) -> Result<(), Error> {
    super::check_expansion_stack()?;
    let mut source = String::new();
    let mut prompt_entries = Vec::new();
    let mut rest = chars.as_str();
    while let Some(at) = memchr::memchr2(b'`', b'\\', rest.as_bytes()) {
        let (literal, after) = rest.split_at(at);
        if let Some(tail) = after.strip_prefix('`') {
            let line = super::source_line(chars.as_str());
            let raw = if rest.len() == chars.as_str().len() {
                literal
            } else {
                source.push_str(literal);
                &source
            };
            let body = super::SubstitutionBody::backquote(raw, line, prompt_entries);
            *chars = tail.chars();
            word.part(Part::Substitution { body, quoted });
            return Ok(());
        }
        source.push_str(literal);
        if super::PROMPT_READING.get()
            && let Some((length, value)) = super::PROMPT_ESCAPES.with_borrow(|entries| {
                super::PromptEscape::at(entries, after[1..].as_ptr().addr())
                    .map(|entry| (entry.length, entry.value.clone()))
            })
        {
            source.push('\\');
            prompt_entries.push(super::PromptEscape {
                position: source.len(),
                length,
                value,
            });
            source.push_str(&after[1..=length]);
            rest = &after[1 + length..];
            continue;
        }
        let mut escaped = after[1..].chars();
        let next = escaped
            .next()
            .ok_or(Error::incomplete_message("unterminated backquote"))?;
        if next != '\n' {
            if !(matches!(next, '$' | '`' | '\\') || quoted && next == '"') {
                source.push('\\');
            }
            source.push(next);
        }
        rest = escaped.as_str();
    }
    Err(Error::incomplete_message("unterminated backquote"))
}

fn alternative_word(chars: &mut Chars<'_>, outer_quoted: bool) -> Result<Word, Error> {
    Ok(parameter_word(
        chars,
        OperandMode::Alternative {
            quoted: outer_quoted,
            assignment: false,
        },
        outer_quoted,
    )?
    .0)
}

enum OperandMode {
    Plain,
    Pattern { global: bool },
    Alternative { quoted: bool, assignment: bool },
}

fn parameter_word(
    chars: &mut Chars<'_>,
    mode: OperandMode,
    quoted_name: bool,
) -> Result<(Word, char), Error> {
    let nested_quoting = ParameterQuoting::for_word(quoted_name);
    let outer_quoted = matches!(mode, OperandMode::Alternative { quoted: true, .. });
    let assignment = matches!(
        mode,
        OperandMode::Alternative {
            assignment: true,
            ..
        }
    );
    let stop_slash = matches!(mode, OperandMode::Pattern { .. });
    let initial_slash_is_literal = matches!(mode, OperandMode::Pattern { global: true });
    let mut word = WordBuilder::default();
    let mut empty = true;
    let mut after_colon = false;
    let quoted_apostrophes = outer_quoted && !super::READ_OPTIONS.get().posix;
    let mut inside_apostrophes = false;
    loop {
        let start = chars.as_str();
        let Some(c) = chars.next() else { break };
        let eligible = empty || after_colon;
        after_colon = false;
        match c {
            ':' if assignment && !outer_quoted => {
                word.part(Part::Unquoted(String::from(":")));
                after_colon = true;
            }
            '~' if eligible && !outer_quoted => {
                let rest = chars.as_str();
                let end = rest.find(['/', ':', '}']).unwrap_or(rest.len());
                let user = &rest[..end];
                if valid_tilde_user(user) {
                    let slash = !stop_slash
                        && super::READ_OPTIONS.get().posix
                        && rest[end..].starts_with('/');
                    let end = end + usize::from(slash);
                    word.part(Part::Tilde(format!("~{}", &rest[..end])));
                    *chars = rest[end..].chars();
                } else {
                    word.push('~');
                }
            }
            '\'' if quoted_apostrophes => {
                inside_apostrophes = !inside_apostrophes;
                word.push(c);
            }
            c if !inside_apostrophes
                && (c == '}' || stop_slash && c == '/' && !(initial_slash_is_literal && empty)) =>
            {
                if empty && !outer_quoted {
                    word.part(Part::Unquoted(String::new()));
                }
                return Ok((word.finish(), c));
            }
            '$' if outer_quoted
                && quoted_name
                && super::READ_OPTIONS.get().extquote
                && !super::READ_OPTIONS.get().posix
                && chars.as_str().starts_with('\'') =>
            {
                chars.next();
                word.literal(&ansi::quoted(chars)?);
            }
            '<' | '>' if !outer_quoted && chars.as_str().starts_with('(') => {
                process_word(chars, &mut word, c == '<')?;
            }
            '$' if outer_quoted && chars.as_str().starts_with('"') => {
                chars.next();
                if !super::READ_OPTIONS.get().extquote {
                    dollar_word(
                        chars,
                        &mut word,
                        true,
                        assignment,
                        ParameterQuoting::DoubleQuoted,
                    )?;
                }
                double_quoted(chars, &mut word, true)?;
            }
            '$' if inside_apostrophes && chars.as_str().starts_with('(') => {
                let source = chars.as_str();
                if let Err(error) =
                    dollar_word(chars, &mut word, outer_quoted, assignment, nested_quoting)
                {
                    let Some(end) = source.find('\'') else {
                        return Err(error);
                    };
                    *chars = source[end..].chars();
                    word.part(Part::InvalidCommandSubstitution);
                }
            }
            '$' => dollar_word(chars, &mut word, outer_quoted, assignment, nested_quoting)?,
            '"' if inside_apostrophes => {}
            '"' => double_quoted(chars, &mut word, outer_quoted)?,
            '\'' if !outer_quoted => quoted(chars, c, &mut word)?,
            '`' => backquote(chars, &mut word, outer_quoted)?,
            '\\' if super::prompt_literal(chars, &mut word) => {}
            '\\' => {
                let next = chars.next().ok_or(Error::incomplete_message(
                    "unterminated parameter expansion",
                ))?;
                if next == '\n' {
                    continue;
                }
                if outer_quoted && !matches!(next, '"' | '$' | '`' | '\\' | '}') {
                    word.push('\\');
                }
                word.push(next);
            }
            _ => {
                let rest = chars.as_str();
                let end = rest
                    .find(|v| {
                        (!outer_quoted && matches!(v, '<' | '>'))
                            || stop_slash && v == '/'
                            || assignment && !outer_quoted && v == ':'
                            || matches!(v, '}' | '$' | '"' | '`' | '\\')
                            || ((!outer_quoted || quoted_apostrophes) && v == '\'')
                    })
                    .unwrap_or(rest.len());
                *chars = rest[end..].chars();
                if outer_quoted {
                    word.literal(&start[..c.len_utf8() + end]);
                } else {
                    word.part(Part::Unquoted(start[..c.len_utf8() + end].to_owned()));
                }
            }
        }
        empty = false;
    }
    Err(Error::incomplete_message(
        "unterminated parameter expansion",
    ))
}

pub(super) fn quoted(
    chars: &mut Chars<'_>,
    quote: char,
    word: &mut WordBuilder,
) -> Result<(), Error> {
    if quote == '\'' {
        let (literal, rest) = chars
            .as_str()
            .split_once(quote)
            .ok_or(Error::Incomplete(Incomplete::SingleQuote))?;
        if literal.contains('\\') && super::PROMPT_ESCAPES.with_borrow(|e| !e.is_empty()) {
            let mut rest = literal;
            while let Some((before, after)) = rest.split_once('\\') {
                word.literal(before);
                let mut tail = after.chars();
                if !super::prompt_literal(&mut tail, word) {
                    word.push('\\');
                }
                rest = tail.as_str();
            }
            word.literal(rest);
        } else {
            word.literal(literal);
        }
        *chars = rest.chars();
        return Ok(());
    }
    double_quoted(chars, word, false)
}

fn quoted_literal_len(bytes: &[u8]) -> usize {
    if matches!(bytes.first(), Some(b'"' | b'\\' | b'$' | b'`')) {
        return 0;
    }
    if bytes.len() < 32 {
        return bytes
            .iter()
            .position(|&b| matches!(b, b'"' | b'\\' | b'$' | b'`'))
            .unwrap_or(bytes.len());
    }
    // Bound both searches. A nearby backtick must not cause another
    // scan of the entire tail for the other three delimiters.
    let mut offset = 0;
    for block in bytes.chunks(512) {
        let end = memchr::memchr3(b'"', b'\\', b'$', block).unwrap_or(block.len());
        if let Some(i) = memchr::memchr(b'`', &block[..end]) {
            return offset + i;
        }
        if end != block.len() {
            return offset + end;
        }
        offset += block.len();
    }
    offset
}

fn double_quoted(
    chars: &mut Chars<'_>,
    word: &mut WordBuilder,
    inside_quoted_operand: bool,
) -> Result<(), Error> {
    let mut empty = true;
    let first = word.next_index();
    loop {
        let start = chars.as_str();
        let Some(c) = chars.next() else { break };
        if c == '"' {
            if empty {
                word.literal("");
            } else {
                word.quoted_group(first);
            }
            return Ok(());
        }
        match c {
            '\\' if super::prompt_literal(chars, word) => {}
            '\\' if inside_quoted_operand
                || matches!(chars.peek(), Some('"' | '$' | '`' | '\\' | '\n')) =>
            {
                let escaped = chars
                    .next()
                    .ok_or(Error::Incomplete(Incomplete::DoubleQuote))?;
                if escaped == '\n' {
                    continue;
                }
                word.push(escaped);
            }
            '$' => dollar(chars, word, true)?,
            '`' => backquote(chars, word, true)?,
            _ => {
                let rest = chars.as_str();
                let end = quoted_literal_len(rest.as_bytes());
                word.literal(&start[..c.len_utf8() + end]);
                *chars = rest[end..].chars();
            }
        }
        empty = false;
    }
    Err(Error::Incomplete(Incomplete::DoubleQuote))
}

fn substitution_body(nested: &str, brace: bool) -> Result<(Vec<super::Statement>, &str), Error> {
    let (tokens, spans, after) = lex_words(
        nested,
        if brace {
            CompactClose::Disabled
        } else {
            CompactClose::Bare
        },
        false,
        None,
        brace,
    )?;
    let source = &nested[..nested.len() - after.len() - 1];
    let body = Reader::new(tokens, spans, source).list(&[])?;
    Ok((body, after))
}

fn command_substitution(
    chars: &mut Chars<'_>,
    quoted: bool,
) -> Result<super::SubstitutionBody, Error> {
    super::check_expansion_stack()?;
    let nested = chars.as_str();
    let use_template = super::LARGE_READ.get()
        && super::aliases::dynamic_substitution(false)
        && super::aliases::current().0.is_none();
    let repeated = if use_template {
        match super::aliases::probe_command(nested, quoted) {
            super::aliases::Probe::Hit(body, after) => {
                *chars = after.chars();
                return Ok(body);
            }
            super::aliases::Probe::Repeated(hash) => Some(hash),
            super::aliases::Probe::Miss => None,
        }
    } else {
        None
    };
    let prior = here_doc::outer_reads();
    let (tokens, spans, after) = lex_words(
        nested,
        if quoted {
            CompactClose::DoubleQuoted
        } else {
            CompactClose::Bare
        },
        false,
        None,
        false,
    )?;
    let source = &nested[..nested.len() - after.len() - 1];
    let outer_document = prior != here_doc::outer_reads();
    let replay = outer_document
        .then(|| here_doc::complete_source(nested, source))
        .flatten();
    let keep_physical = outer_document && replay.is_none();
    let parse = || {
        let parsed = Reader::new(tokens, spans, source).list(&[])?;
        Ok(super::SubstitutionBody::new(
            parsed,
            replay.as_deref().unwrap_or(source),
            super::source_line(source),
            keep_physical,
        ))
    };
    // Outside POSIX mode, aliases active at execution can change the inner
    // grammar, but cannot change which parenthesis ends the physical word.
    let body = if super::aliases::dynamic_substitution(keep_physical)
        && super::aliases::current().may_occur(source)
    {
        super::aliases::with(Default::default(), parse)?
    } else {
        parse()?
    };
    if let Some(hash) = repeated
        && !outer_document
    {
        super::aliases::remember_command(hash, source, &body);
    }
    *chars = after.chars();
    Ok(body)
}

pub(super) fn nested_program(chars: &mut Chars<'_>) -> Result<Vec<super::Statement>, Error> {
    super::check_expansion_stack()?;
    let nested = chars.as_str();
    let (body, after) = substitution_body(nested, false)?;
    *chars = after.chars();
    Ok(body)
}

fn process_word(chars: &mut Chars<'_>, word: &mut WordBuilder, input: bool) -> Result<(), Error> {
    chars.next();
    let body = nested_program(chars)?;
    word.part(Part::Process { body, input });
    Ok(())
}

fn process_start(source: &str) -> bool {
    source.starts_with("<(") || source.starts_with(">(")
}

// These bytes never introduce quoting, expansion, assignment or a shell operator.
pub(crate) fn plain_byte(byte: u8) -> bool {
    !byte.is_ascii()
        || byte.is_ascii_alphanumeric()
        || matches!(byte, b'_' | b'-' | b'/' | b'.' | b':')
}

pub(super) fn plain_prefix(source: &str) -> usize {
    source.bytes().take_while(|&b| plain_byte(b)).count()
}

fn plain_word_end(byte: &u8) -> bool {
    matches!(
        byte,
        b' ' | b'\t' | b'\n' | b';' | b'|' | b'&' | b'(' | b')'
    )
}

pub(super) fn separator(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\n' | ';' | '|' | '&' | '<' | '>' | '(' | ')'
    )
}

pub(super) fn arithmetic_clauses(source: &str) -> Result<[&str; 3], Error> {
    let mut chars = source.chars();
    let mut fields = [""; 3];
    let mut index = 0;
    let mut start = 0;
    let mut depth = 0usize;
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '"' | '\'' => quoted(&mut chars, c, &mut WordBuilder::default())?,
            '`' => backquote(&mut chars, &mut WordBuilder::default(), true)?,
            '$' if chars.as_str().starts_with('\'') => {
                chars.next();
                ansi::quoted(&mut chars)?;
            }
            '$' if chars.as_str().starts_with(['(', '{']) => {
                dollar(&mut chars, &mut WordBuilder::default(), true)?
            }
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => {
                if index >= 2 {
                    return Err(Error::Invalid("arithmetic for requires three expressions"));
                }
                let end = source.len() - chars.as_str().len();
                fields[index] = &source[start..end - 1];
                start = end;
                index += 1;
            }
            _ => {}
        }
    }
    if index != 2 {
        return Err(Error::Invalid("arithmetic for requires three expressions"));
    }
    fields[2] = &source[start..];
    Ok(fields)
}

pub(crate) fn initializer_index_word(source: &str) -> Result<Word, Error> {
    scan_subscript(source, SubscriptMode::InitializerIndex, None)
}

pub(crate) fn arithmetic_word(source: &str) -> Result<crate::word::Word, Error> {
    subscript_word(source, false)
}

pub(crate) fn subscript_word(source: &str, associative: bool) -> Result<crate::word::Word, Error> {
    let needs_scan = source.is_empty()
        || associative && source.starts_with('~')
        || source
            .bytes()
            .any(|b| matches!(b, b'$' | b'`' | b'"' | b'\\' | b'\''));
    if !needs_scan {
        return Ok(Word::Literal(source.into()));
    }
    let mode = if associative {
        SubscriptMode::Associative
    } else {
        SubscriptMode::Arithmetic
    };
    scan_subscript(source, mode, None)
}

// Keep an associative key as one shell word during arithmetic expansion. Its
// expanded characters are data, even when they include a bracket or backslash.
fn legacy_key_parameters(word: &Word) -> bool {
    match word {
        Word::Literal(_) => true,
        Word::Expanded(parts) => parts.iter().all(|part| match part {
            Part::Text(_) | Part::Unquoted(_) | Part::Pattern(_) => true,
            Part::Parameter { name, .. } | Part::BraceParameter(name) => is_identifier(name),
            Part::Alternative(alt) => {
                is_identifier(&alt.name)
                    && !crate::stack_budget_exceeded()
                    && legacy_key_parameters(&alt.word)
            }
            _ => false,
        }),
        Word::Declaration(_) => false,
    }
}

pub(crate) fn arithmetic_segments(
    source: &str,
    session: &crate::Session,
    legacy: bool,
) -> Result<(Vec<(Word, Word)>, Word), Error> {
    let mut keys = Vec::new();
    let tail = scan_subscript(
        source,
        SubscriptMode::Arithmetic,
        Some(&mut |prefix, rest| {
            let start = source.len() - rest.len() - 1;
            let before = &source[..start];
            let name = before
                .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap_or("");
            if !is_identifier(name)
                || before[..start - name.len()].ends_with('$')
                || !session.is_associative(name)
            {
                return Ok(false);
            }
            let size = super::index_end(&source[start..])?;
            prefix.push('[');
            let raw = &source[start + 1..start + size - 1];
            // Older arithmetic syntax removes double quotes in its first pass.
            // Preserve the ordinary shell quoting boundary around substitutions.
            let simple = legacy
                .then(|| arithmetic_word(raw).ok())
                .flatten()
                .filter(legacy_key_parameters);
            let first = match simple {
                Some(word) => word,
                None => subscript_word(raw, true)?,
            };
            keys.push((std::mem::take(prefix).finish(), first));
            *rest = &source[start + size..];
            prefix.push(']');
            Ok(true)
        }),
    )?;
    Ok((keys, tail))
}

pub(crate) fn associative_pair_word(source: &str, assignment_value: bool) -> Result<Word, Error> {
    let mode = if assignment_value {
        SubscriptMode::PairValue
    } else {
        SubscriptMode::PairKey
    };
    scan_subscript(source, mode, None)
}

enum SubscriptMode {
    Arithmetic,
    InitializerIndex,
    Associative,
    PairKey,
    PairValue,
}

pub(crate) fn tilde_prefix(source: &str, colon_delimits: bool) -> Option<(&str, &str)> {
    let rest = source.strip_prefix('~')?;
    let end = rest
        .find(|c| c == '/' || colon_delimits && c == ':')
        .unwrap_or(rest.len());
    valid_tilde_user(&rest[..end]).then(|| source.split_at(end + 1))
}

type SubscriptBracket<'a, 'b> =
    dyn FnMut(&mut WordBuilder, &mut &'a str) -> Result<bool, Error> + 'b;

fn scan_subscript<'a>(
    source: &'a str,
    mode: SubscriptMode,
    mut bracket: Option<&mut SubscriptBracket<'a, '_>>,
) -> Result<Word, Error> {
    let associative = !matches!(
        mode,
        SubscriptMode::Arithmetic | SubscriptMode::InitializerIndex
    );
    let single_quotes = associative || matches!(mode, SubscriptMode::InitializerIndex);
    let pair = matches!(mode, SubscriptMode::PairKey | SubscriptMode::PairValue);
    let mut chars = source.chars();
    let mut word = WordBuilder::default();
    if associative && let Some((prefix, rest)) = tilde_prefix(source, pair) {
        word.part(Part::Tilde(prefix.to_owned()));
        chars = rest.chars();
    }
    while let Some(c) = chars.next() {
        match c {
            ':' if matches!(mode, SubscriptMode::PairValue) => {
                word.push(c);
                if let Some((prefix, rest)) = tilde_prefix(joined(chars.as_str()), true) {
                    word.part(Part::Tilde(prefix.to_owned()));
                    chars = rest.chars();
                }
            }
            '<' | '>'
                if matches!(mode, SubscriptMode::PairValue) && chars.as_str().starts_with('(') =>
            {
                process_word(&mut chars, &mut word, c == '<')?;
            }
            '[' => {
                let mut rest = chars.as_str();
                if let Some(read) = &mut bracket
                    && read(&mut word, &mut rest)?
                {
                    chars = rest.chars();
                } else {
                    word.push(c);
                }
            }
            '"' => quoted(&mut chars, c, &mut word)?,
            '\'' if single_quotes => quoted(&mut chars, c, &mut word)?,
            '$' if single_quotes && chars.as_str().starts_with('\'') => {
                chars.next();
                word.literal(&ansi::quoted(&mut chars)?);
            }
            '$' if chars.as_str().starts_with('"') => {
                chars.next();
                quoted(&mut chars, '"', &mut word)?;
            }
            '$' => dollar(&mut chars, &mut word, !associative)?,
            '`' => backquote(&mut chars, &mut word, true)?,
            '\\' => {
                let next = chars
                    .next()
                    .ok_or(Error::incomplete_message("trailing arithmetic escape"))?;
                if next != '\n' {
                    if matches!(mode, SubscriptMode::Arithmetic)
                        && !matches!(next, '$' | '`' | '"' | '\\')
                    {
                        word.push('\\');
                    }
                    word.push(next);
                }
            }
            _ => word.push(c),
        }
    }
    Ok(word.finish())
}

fn arithmetic_source(chars: &mut Chars<'_>) -> Result<String, Error> {
    // A nested `$((` re-enters through dollar without passing another check.
    super::check_expansion_stack()?;
    let source = chars.as_str();
    let mut depth = 0usize;
    while let Some(c) = chars.next() {
        match c {
            '\'' | '"' => quoted(chars, c, &mut WordBuilder::default())?,
            '\\' => {
                chars.next();
            }
            '$' if chars.as_str().starts_with('\'') => {
                chars.next();
                ansi::quoted(chars)?;
            }
            '$' if chars.as_str().starts_with(['(', '{']) => {
                dollar(chars, &mut WordBuilder::default(), false)?
            }
            '`' => backquote(chars, &mut WordBuilder::default(), false)?,
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            ')' if joined(chars.as_str()).starts_with(')') => {
                let end = source.len() - chars.as_str().len() - 1;
                *chars = joined(chars.as_str())[1..].chars();
                return Ok(source[..end].replace("\\\n", ""));
            }
            ')' if joined(chars.as_str()).trim().is_empty() => {
                return Err(Error::incomplete_message("continued arithmetic delimiter"));
            }
            ')' => {
                return Err(Error::ArithmeticClose);
            }
            _ => {}
        }
    }
    Err(Error::incomplete_message(
        "unterminated arithmetic expression",
    ))
}

pub(super) fn pattern_parts(
    chars: &mut Chars<'_>,
    word: &mut WordBuilder,
    group: Option<char>,
) -> Result<(), Error> {
    let mut raw = group.map_or_else(String::new, |op| op.to_string());
    let mut depth = 0usize;
    while let Some(c) = chars.peek() {
        if group.is_none()
            && depth == 0
            && matches!(c, ' ' | '\t' | '\n' | ';' | '&' | '<' | '>' | ')')
        {
            break;
        }
        chars.next();
        if matches!(c, '\'' | '"' | '\\' | '`' | '$') && !raw.is_empty() {
            word.part(Part::Pattern(std::mem::take(&mut raw)));
        }
        match c {
            '\'' | '"' => quoted(chars, c, word)?,
            '\\' => {
                let escaped = chars.next().ok_or(Error::incomplete_message(
                    "trailing regular expression escape",
                ))?;
                if escaped != '\n' {
                    word.push(escaped);
                }
            }
            '$' if chars.peek().is_some_and(|next| {
                next.is_ascii_alphanumeric()
                    || matches!(
                        next,
                        '{' | '(' | '_' | '@' | '*' | '?' | '$' | '#' | '!' | '-' | '\'' | '"'
                    )
            }) =>
            {
                dollar(chars, word, false)?
            }
            '`' => backquote(chars, word, false)?,
            '(' => {
                depth += 1;
                raw.push(c);
            }
            ')' => {
                depth = depth.saturating_sub(1);
                raw.push(c);
                if group.is_some() && depth == 0 {
                    break;
                }
            }
            _ => raw.push(c),
        }
    }
    if !raw.is_empty() {
        word.part(Part::Pattern(raw));
    }
    if group.is_some() && depth != 0 {
        return Err(Error::incomplete_message("unterminated extended pattern"));
    }
    Ok(())
}

fn pattern_chunk(
    chars: &mut Chars<'_>,
    word: &mut WordBuilder,
    start: &str,
    extended: bool,
    assignment: bool,
) {
    // Keep the spelling of ranges and classes after the first wildcard or
    // expansion. Quoted and escaped pieces take a separate, literal path.
    let rest = chars.as_str();
    let end = rest
        .find(|c| separator(c) || matches!(c, '\'' | '"' | '\\' | '$' | '`' | '{' | ',' | '}'))
        .unwrap_or(rest.len());
    // An unquoted colon in an assignment starts a new tilde prefix. Leave
    // both bytes for the word reader, even after an expansion or wildcard.
    let end = if assignment {
        start[..start.len() - rest.len() + end]
            .find(":~")
            .map_or(end, |pos| pos.saturating_sub(start.len() - rest.len()))
    } else {
        end
    };
    // Leave the operator before the next opening parenthesis for the group reader.
    let end = if extended
        && rest[end..].starts_with('(')
        && rest[..end].ends_with(['?', '*', '+', '@', '!'])
    {
        end - 1
    } else {
        end
    };
    let len = start.len() - rest.len() + end;
    word.part(Part::Pattern(start[..len].into()));
    *chars = rest[end..].chars();
}

pub(super) fn command_position(tokens: &[Token]) -> bool {
    for token in tokens.iter().rev() {
        match token {
            word if matches!(
                word.keyword(),
                Some("if" | "while" | "until" | "elif" | "then" | "else" | "do" | "!" | "{")
            ) =>
            {
                continue;
            }
            Token::Reserved(_)
            | Token::TimeUtility
            | Token::Word(_)
            | Token::Arithmetic(_)
            | Token::DescriptorName(_)
            | Token::Redirect(..)
            | Token::BothRedirect(_) => return false,
            _ => return true,
        }
    }
    true
}

// Builtin declaration operands are shell words. A quoted space belongs to the
// key; an unquoted space separates two arguments before the builtin sees them.
fn declaration_word(prefix: &str) -> bool {
    if !prefix.bytes().any(|b| separator(char::from(b))) {
        return true;
    }
    let mut chars = prefix.chars();
    let mut word = WordBuilder::default();
    while let Some(c) = chars.next() {
        let result = match c {
            '\'' | '"' => quoted(&mut chars, c, &mut word),
            '`' => backquote(&mut chars, &mut word, false),
            '$' if chars.as_str().starts_with(['(', '{']) => dollar(&mut chars, &mut word, false),
            '<' | '>' if chars.as_str().starts_with('(') => {
                process_word(&mut chars, &mut word, c == '<')
            }
            '\\' => {
                chars.next();
                continue;
            }
            c if separator(c) => return false,
            _ => continue,
        };
        if result.is_err() {
            return false;
        }
    }
    true
}

#[derive(Clone, Copy)]
enum AssignmentPosition {
    Prefix,
    Declaration,
    Arguments,
}

fn indexed_assignment_position(
    mut tokens: &[Token],
    previous: Option<(usize, AssignmentPosition)>,
) -> AssignmentPosition {
    use AssignmentPosition::*;

    let mut operands = false;
    while let Some((last, before)) = tokens.split_last() {
        if let Some((count, position)) = previous
            && count == tokens.len()
        {
            return match position {
                Prefix if operands => Arguments,
                other => other,
            };
        }
        if matches!(
            last,
            Token::Word(_) | Token::Reserved(_) | Token::TimeUtility
        ) && let Some((Token::Redirect(..) | Token::BothRedirect(_), prefix)) =
            before.split_last()
        {
            tokens = prefix;
            continue;
        }
        if (matches!(last.keyword(), Some("!" | "time")) || matches!(last, Token::TimeUtility))
            && command_position(before)
        {
            return if operands { Arguments } else { Prefix };
        }
        if matches!(last, Token::Word(w) if w.assignment.is_some())
            || matches!(last, Token::DescriptorName(_))
        {
            tokens = before;
            continue;
        }
        if let Token::Word(word) = last {
            if matches!(
                word.word.as_literal(),
                Some("declare" | "typeset" | "local" | "export" | "readonly")
            ) {
                let before = match before.split_last() {
                    Some((Token::Word(w), prefix)) if w.word.as_literal() == Some("command") => {
                        prefix
                    }
                    _ => before,
                };
                if command_position(before) {
                    return Declaration;
                }
            }
            operands = true;
            tokens = before;
            continue;
        }
        return if !operands && command_position(tokens) {
            Prefix
        } else {
            Arguments
        };
    }
    if operands { Arguments } else { Prefix }
}

type Lexed<'a> = (Vec<Token>, Vec<(usize, usize)>, &'a str);

pub(super) fn lex(source: &str, substitution: bool, final_input: bool) -> Result<Lexed<'_>, Error> {
    lex_words(
        source,
        if substitution {
            CompactClose::Bare
        } else {
            CompactClose::Disabled
        },
        final_input,
        None,
        false,
    )
}

pub(super) fn lex_initializer(source: &str) -> Result<Lexed<'_>, Error> {
    lex_words(source, CompactClose::Disabled, true, Some(1), false)
}

pub(super) fn lex_joined(
    source: &str,
    final_input: bool,
    boundary: usize,
    aliases: crate::alias::Aliases,
) -> Result<Lexed<'_>, Error> {
    super::with_source_lines(source, || {
        scan(
            source,
            CompactClose::Disabled,
            final_input,
            None,
            false,
            Some((boundary, aliases)),
            false,
        )
    })
}

// A large multiline unit can dirty several intermediate token and span
// buffers in Darwin malloc. Reserve address space for both once the lexer has
// observed enough real tokens. Copy only initialized entries and fall back
// under VM limits.
#[cfg(target_os = "macos")]
fn reserve_large_script_tokens(tokens: &mut Vec<Token>, spans: &mut Vec<(usize, usize)>) {
    fn reserve<T>(items: &mut Vec<T>) {
        let capacity = crate::macos_allocator::MAPPED_MIN.div_ceil(size_of::<T>());
        if items.capacity() < capacity {
            let mut mapped = Vec::new();
            if mapped.try_reserve_exact(capacity).is_ok() {
                mapped.append(items);
                *items = mapped;
            }
        }
    }
    reserve(tokens);
    if crate::TransientPages::active() {
        reserve(spans);
    }
}

pub(super) fn check_batch(source: &str) -> Result<Lexed<'_>, Error> {
    scan(
        source,
        CompactClose::Disabled,
        false,
        None,
        false,
        None,
        true,
    )
}

fn lex_words(
    source: &str,
    compact: CompactClose,
    final_input: bool,
    array_level: Option<usize>,
    brace_substitution: bool,
) -> Result<Lexed<'_>, Error> {
    super::with_source_lines(source, || {
        scan(
            source,
            compact,
            final_input,
            array_level,
            brace_substitution,
            None,
            false,
        )
    })
}

fn operator(
    c: char,
    chars: &mut Chars<'_>,
    in_test: bool,
    parentheses: &mut usize,
    array_level: &mut Option<usize>,
) -> Result<Token, Error> {
    Ok(match c {
        ';' if chars.consume(";") => {
            if chars.consume("&") {
                Token::EndArm(CaseEnd::Retest)
            } else {
                Token::EndArm(CaseEnd::Stop)
            }
        }
        ';' if chars.consume("&") => Token::EndArm(CaseEnd::FallThrough),
        ';' => Token::End,
        '(' if chars.as_str().starts_with('(') && !in_test => {
            let mut tail = chars.clone();
            tail.next();
            match arithmetic_source(&mut tail) {
                Ok(expression) => {
                    *chars = tail;
                    Token::Arithmetic(expression)
                }
                Err(Error::Invalid(_) | Error::ArithmeticClose) => {
                    *parentheses += 1;
                    Token::LeftParen
                }
                Err(e) => return Err(e),
            }
        }
        '(' => {
            *parentheses += 1;
            Token::LeftParen
        }
        ')' => {
            if *array_level == Some(*parentheses) {
                *array_level = None;
            }
            *parentheses = parentheses.saturating_sub(1);
            Token::RightParen
        }
        '|' if chars.consume("|") => Token::Or,
        '|' if chars.consume("&") => Token::PipeBoth,
        '|' => Token::Pipe,
        '&' if chars.consume("&") => Token::And,
        '&' if chars.consume(">") => {
            if chars.as_str().starts_with('>') {
                chars.next();
                Token::BothRedirect(Target::Append)
            } else {
                Token::BothRedirect(Target::Write)
            }
        }
        '&' => Token::Background,
        op => redirect(chars, op, if op == '<' { 0 } else { 1 })?,
    })
}

fn parameter_name(name: &str) -> std::borrow::Cow<'static, str> {
    // The lexer already validated the name. Borrow the one-byte spelling of
    // positional parameters, common variables and special parameters.
    const GRAPHIC: &str = r##"!"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\]^_`abcdefghijklmnopqrstuvwxyz{|}~"##;
    match name.as_bytes() {
        [byte @ b'!'..=b'~'] => {
            let i = usize::from(*byte - b'!');
            std::borrow::Cow::Borrowed(&GRAPHIC[i..=i])
        }
        _ if let Some(special) = match name {
            "HOME" => Some("HOME"),
            "PATH" => Some("PATH"),
            "IFS" => Some("IFS"),
            "PWD" => Some("PWD"),
            "LINENO" => Some("LINENO"),
            "BASH_SOURCE" => Some("BASH_SOURCE"),
            "FUNCNAME" => Some("FUNCNAME"),
            "REPLY" => Some("REPLY"),
            _ => None,
        } =>
        {
            std::borrow::Cow::Borrowed(special)
        }
        _ => std::borrow::Cow::Owned(name.to_owned()),
    }
}

// Read one word or reserved spelling. The outer scanner owns command position,
// pending here-documents and the nesting of compound commands.
fn scan_word(
    chars: &mut Chars<'_>,
    first: char,
    tokens: &[Token],
    previous_assignment: &mut Option<(usize, AssignmentPosition)>,
    array_item: bool,
    final_input: bool,
    extended: bool,
) -> Result<Option<Token>, Error> {
    let mut word = WordBuilder::default();
    let mut protected = false;
    let mut started = false;
    let mut pattern_context = false;
    let mut braces = 0usize;
    // An apparent close with no comma can be literal in {a}a,b}1.
    // Keep its index so an unmatched close never rescans the word.
    let mut retry_close = None;
    let mut retry_comma = false;
    let mut group_comma = false;
    let mut closed_brace = false;
    let mut assignment = None;
    let mut after_colon = false;
    let start = chars.as_str();
    // Copy an ordinary word in one piece. Keep indexed assignments and
    // expansion syntax on the full word reader.
    let plain = match first {
        '{' | '}' => 1,
        // A leading hash reaches the word reader only when it is literal.
        '#' => 1 + plain_prefix(&start[1..]),
        _ => plain_prefix(start),
    };
    // An unquoted name=value with a plain right-hand side is already one
    // complete literal. Leave tildes, globs, substitutions and quoted tails
    // to the ordinary word reader.
    if start.as_bytes().get(plain) == Some(&b'=') && is_identifier(&start[..plain]) {
        let end = plain + 1 + plain_prefix(&start[plain + 1..]);
        if start.as_bytes().get(end).is_none_or(plain_word_end) {
            *chars = start[end..].chars();
            return Ok(Some(Token::Word(LexWord {
                word: Word::Literal(start[..end].into()),
                assignment: std::num::NonZeroUsize::new(plain),
                protected: false,
            })));
        }
        // Keep the already scanned assignment prefix when the value contains
        // quotes or expansions. A colon can introduce a subsequent tilde.
        assignment = std::num::NonZeroUsize::new(plain);
        word.literal(&start[..end]);
        *chars = start[end..].chars();
        after_colon = start.as_bytes()[end - 1] == b':';
        started = true;
    }
    if plain > 0 && start.as_bytes().get(plain).is_none_or(plain_word_end) {
        let literal = &start[..plain];
        if let Some(fixed) = super::reserved_spelling(literal) {
            let token = if fixed == "time"
                && super::READ_OPTIONS.get().time_options_external
                && start[plain..]
                    .trim_start_matches([' ', '\t'])
                    .starts_with('-')
            {
                Token::TimeUtility
            } else {
                Token::Reserved(fixed)
            };
            *chars = start[plain..].chars();
            return Ok(Some(token));
        }
        *chars = start[plain..].chars();
        return Ok(Some(Token::Word(LexWord {
            word: Word::Literal(literal.into()),
            protected: false,
            assignment: None,
        })));
    } else if matches!(start.as_bytes().get(plain), Some(b'[' | b'\\'))
        && let Some((prefix, consumed)) = super::array::assignment_prefix(start)
        && (if plain == 0 {
            array_item
        } else {
            let position = indexed_assignment_position(tokens, *previous_assignment);
            *previous_assignment = Some((tokens.len(), position));
            match position {
                AssignmentPosition::Prefix => true,
                AssignmentPosition::Declaration => declaration_word(&prefix),
                AssignmentPosition::Arguments => false,
            }
        })
    {
        word.literal(&prefix);
        word.push('=');
        assignment = std::num::NonZeroUsize::new(prefix.len());
        *chars = start[consumed..].chars();
        started = true;
    }
    while let Some(c) = chars.peek() {
        if separator(c) && !process_start(chars.as_str()) {
            break;
        }
        let rest = chars.as_str();
        chars.next();
        let follows_colon = after_colon;
        after_colon = c == ':';
        match c {
            '<' | '>' => {
                process_word(chars, &mut word, c == '<')?;
            }
            '\'' | '"' => {
                protected = true;
                quoted(chars, c, &mut word)?;
            }
            '\\' if super::prompt_literal(chars, &mut word) => {
                protected = true;
            }
            '\\' => {
                let escaped = match chars.next() {
                    Some(c) => c,
                    None if final_input => '\\',
                    None => {
                        return Err(Error::incomplete_message("trailing backslash"));
                    }
                };
                if escaped == '\n' {
                    after_colon = follows_colon;
                    if chars.as_str().is_empty() && !final_input {
                        return Err(Error::incomplete_message("line continuation"));
                    }
                    continue;
                }
                protected = true;
                word.push(escaped);
            }
            '$' => {
                protected |= chars.as_str().starts_with(['\'', '"']);
                *chars = joined(chars.as_str()).chars();
                if braces > 0 && chars.as_str().starts_with([',', '}']) {
                    word.part(Part::Brace("$"));
                    pattern_context = true;
                    started = true;
                    continue;
                }
                let named = chars
                    .as_str()
                    .as_bytes()
                    .first()
                    .copied()
                    .is_some_and(crate::word::is_name_start);
                dollar_word(
                    chars,
                    &mut word,
                    false,
                    assignment.is_some(),
                    ParameterQuoting::Unquoted,
                )?;
                if named
                    && (chars.as_str().starts_with('{')
                        || braces > 0 && chars.as_str().starts_with([',', '}']))
                {
                    word.brace_parameter();
                }
                pattern_context = true;
            }
            '[' | '{'
                if !started && joined(chars.as_str()).chars().next().is_none_or(separator) =>
            {
                word.push(c)
            }
            '`' => {
                backquote(chars, &mut word, false)?;
                pattern_context = true;
            }
            '[' if !started
                && chars.as_str().starts_with('[')
                && chars.as_str()[1..].chars().next().is_none_or(separator) =>
            {
                word.literal("[[");
                chars.next();
            }
            '{' => {
                pattern_context = true;
                let tail = chars.as_str();
                if let Some(end) = tail
                    .bytes()
                    .position(|b| !b.is_ascii_alphanumeric() && !matches!(b, b'+' | b'-' | b'.'))
                    && tail.as_bytes()[end] == b'}'
                    && let Some(range) = crate::word::brace::Range::parse(&tail[..end])
                {
                    word.part(Part::Range(Box::new(range)));
                    *chars = tail[end + 1..].chars();
                } else {
                    if braces == 0 {
                        group_comma = false;
                    }
                    word.part(Part::Brace("{"));
                    braces += 1;
                }
            }
            '}' if braces > 0 => {
                if braces == 1 && !group_comma && retry_close.is_none() {
                    retry_close = Some(word.next_index());
                }
                word.part(Part::Brace("}"));
                braces -= 1;
                closed_brace = true;
            }
            '}' if retry_comma => {
                word.reopen_brace(retry_close.take().unwrap());
                retry_comma = false;
                word.part(Part::Brace("}"));
            }
            ',' if braces > 0 || retry_close.is_some() => {
                group_comma |= braces == 1;
                retry_comma |= braces == 0;
                word.part(Part::Brace(","));
            }
            '@' | '?' | '*' | '+' | '!' if extended && chars.as_str().starts_with('(') => {
                pattern_parts(chars, &mut word, Some(c))?;
                pattern_context = true;
            }
            '*' | '?' | '[' => {
                pattern_context = true;
                pattern_chunk(chars, &mut word, rest, extended, assignment.is_some());
            }
            '=' if assignment.is_none() && !protected => {
                let prefix = &start[..start.len() - rest.len()];
                let logical;
                let prefix = if prefix.contains('\\') {
                    logical = prefix.replace("\\\n", "");
                    &logical
                } else {
                    prefix
                };
                if is_identifier(prefix.strip_suffix('+').unwrap_or(prefix)) {
                    assignment = std::num::NonZeroUsize::new(prefix.len());
                }
                word.push(c);
            }
            '~' if braces != 0
                || closed_brace && start[..start.len() - rest.len()].ends_with('}')
                || !started
                    && chars
                        .as_str()
                        .find(|c: char| c == '{' || c == '/' || separator(c))
                        .is_some_and(|i| {
                            chars.as_str()[i..].starts_with('{')
                                && valid_tilde_user(&chars.as_str()[..i])
                        }) =>
            {
                pattern_context = true;
                let tilde = if chars.as_str().starts_with('+') {
                    chars.next();
                    "~+"
                } else if chars.as_str().starts_with('-') {
                    chars.next();
                    "~-"
                } else {
                    "~"
                };
                word.part(Part::BraceTilde(tilde));
            }
            '~' if !started
                || assignment.is_some_and(|length| {
                    follows_colon
                        || start.len() - rest.len() == length.get() + 1
                        || start[..start.len() - rest.len()].ends_with('=')
                            && start[..start.len() - rest.len()].replace("\\\n", "").len()
                                == length.get() + 1
                }) =>
            {
                let length = chars
                    .as_str()
                    .find(|c| c == '/' || assignment.is_some() && c == ':' || separator(c))
                    .unwrap_or(chars.as_str().len());
                let suffix = &chars.as_str()[..length];
                // Only consume a complete unquoted prefix. Quotes, escapes and
                // expansions inside a login name must go through the word reader.
                if valid_tilde_user(suffix) {
                    let rest = chars.as_str();
                    let slash = super::READ_OPTIONS.get().posix && rest[length..].starts_with('/');
                    let end = length + usize::from(slash);
                    word.part(Part::Tilde(format!("~{}", &rest[..end])));
                    *chars = rest[end..].chars();
                } else {
                    word.push(c);
                }
            }
            _ if pattern_context => {
                pattern_chunk(chars, &mut word, rest, extended, assignment.is_some())
            }
            _ if !c.is_ascii() || plain_byte(c as u8) => {
                let len = plain_prefix(chars.as_str());
                let end = c.len_utf8() + len;
                after_colon = rest.as_bytes()[end - 1] == b':';
                word.literal(&rest[..end]);
                *chars = chars.as_str()[len..].chars();
            }
            _ => word.push(c),
        }
        started = true;
    }
    if !started {
        return Ok(None);
    }
    Ok(Some(Token::Word(LexWord {
        word: word.finish(),
        protected,
        assignment,
    })))
}

// Recognize a pattern after an arm terminator or a standalone case header.
// Ambiguous headers still go through the full parser.
fn closes_case_pattern(tokens: &[Token], unparenthesized: bool) -> bool {
    let mut rest = tokens;
    while let Some((pattern, before)) = rest.split_last() {
        if !matches!(
            pattern,
            Token::Word(_) | Token::Reserved(_) | Token::TimeUtility
        ) {
            return false;
        }
        if let Some((Token::Pipe, earlier)) = before.split_last() {
            rest = earlier;
            continue;
        }
        if pattern.keyword() == Some("esac") {
            return false;
        }
        let mut end = before.len();
        while end > 0 && matches!(before[end - 1], Token::Newline) {
            end -= 1;
        }
        let Some((last, before_in)) = before[..end].split_last() else {
            return false;
        };
        match last {
            Token::EndArm(_) => return true,
            token if unparenthesized && token.keyword() == Some("in") => {}
            _ => return false,
        }
        let mut idx = before_in.len();
        while idx > 0 && matches!(before_in[idx - 1], Token::Newline) {
            idx -= 1;
        }
        let Some((subject, before_subject)) = before_in[..idx].split_last() else {
            return false;
        };
        if !matches!(
            subject,
            Token::Word(_) | Token::Reserved(_) | Token::TimeUtility
        ) {
            return false;
        }
        let Some((case_tok, prefix)) = before_subject.split_last() else {
            return false;
        };
        return case_tok.keyword() == Some("case") && command_position(prefix);
    }
    false
}

fn test_binary_position(tokens: &[Token], opener: usize) -> bool {
    tokens.len() > opener + 1
        && !matches!(
            tokens.last(),
            None | Some(Token::And | Token::Or | Token::LeftParen | Token::Newline)
        )
        && !matches!(tokens.last().and_then(Token::keyword), Some("!"))
}

fn probe_list(tokens: &[Token], spans: &[(usize, usize)], source: &str) -> Result<(), Error> {
    let _warnings = super::ReadWarnings::begin();
    Reader::new(tokens.to_vec(), spans.to_vec(), source)
        .list(&[])
        .map(drop)
}

fn scan(
    source: &str,
    compact: CompactClose,
    final_input: bool,
    mut array_level: Option<usize>,
    brace_substitution: bool,
    mut resume_aliases: Option<(usize, crate::alias::Aliases)>,
    batch: bool,
) -> Result<Lexed<'_>, Error> {
    let substitution = compact != CompactClose::Disabled;
    let _here_scan = here_doc::Scan::enter(source, final_input);
    let mut chars = source.chars();
    let mut parentheses = 0usize;
    let mut saw_case = false;
    let mut open_cases = 0usize;
    let mut saw_case_alias = false;
    let mut brace_groups = Vec::new();
    let mut alias_opens_group = false;
    let sub_aliases = if (substitution || brace_substitution) && super::READ_OPTIONS.get().posix {
        super::aliases::current()
    } else {
        Default::default()
    };
    // A literal command at the start of a list takes the following "case"
    // as an argument. Keep the grammar fallback for prefixes (time, coproc,
    // function, aliases) and any other ambiguous context.
    let case_may_open = |tokens: &[Token]| {
        !matches!(tokens.split_last(), Some((Token::Word(command), before))
            if command.assignment.is_none()
                && command.word.as_literal().is_some_and(|name| sub_aliases.get(name).is_none())
                && matches!(before.last(), None | Some(Token::End | Token::Newline | Token::And
                    | Token::Or | Token::Pipe | Token::PipeBoth | Token::Background)))
    };
    let mut in_test = false;
    let mut test_opener = 0;
    let mut pattern_next: Option<bool> = None;
    let mut pending_docs = Vec::new();
    // Short function bodies typically fit in one allocation. Cap the estimate
    // because the source can also be one very long quoted word.
    let capacity = (source.len() / 3).min(32);
    let (mut tokens, mut spans) = super::TOKEN_BUFFERS.take();
    let capacity = if batch {
        640
    } else if source.len() >= 1024 && tokens.capacity() <= 32 {
        // Probe a bounded prefix so one long quoted argument does not reserve a token per byte.
        let sample = &source.as_bytes()[..1024];
        let lines = memchr::memchr_iter(b'\n', sample).count();
        capacity.max(
            (source.len() / 1024)
                .saturating_mul(lines * 4)
                .min(super::MAX_CACHED_TOKENS),
        )
    } else {
        capacity
    };
    #[cfg(target_os = "macos")]
    let mut large_script = !substitution && !brace_substitution && source.len() >= 64 * 1024;
    tokens.reserve(capacity);
    spans.reserve(capacity);
    let mut token_start = 0;
    let mut previous_assignment = None;
    while let Some(c) = chars.peek() {
        let offset = source.len() - chars.as_str().len();
        if resume_aliases
            .as_ref()
            .is_some_and(|(boundary, _)| offset >= *boundary)
            && let Some((_, live)) = resume_aliases.take()
        {
            super::aliases::resume(live);
        }
        spans.resize(tokens.len(), (token_start, offset));
        token_start = offset;
        if matches!(c, ' ' | '\t') {
            chars = chars.as_str().trim_start_matches([' ', '\t']).chars();
            continue;
        }
        // A continued physical line does not start a word or consume the
        // pending pattern operand of [[ ... =~ ... ]] or [[ ... == ... ]].
        if c == '\\'
            && let Some(rest) = chars.as_str().strip_prefix("\\\n")
        {
            if rest.is_empty() && !final_input {
                return Err(Error::incomplete_message("line continuation"));
            }
            chars = rest.chars();
            continue;
        }
        let complete_list = std::cell::OnceCell::new();
        let complete = || {
            *complete_list.get_or_init(|| probe_list(&tokens, &spans, &source[..offset]).is_ok())
        };
        if brace_substitution
            && c == '}'
            && (command_position(&tokens)
                || tokens
                    .last()
                    .and_then(Token::keyword)
                    .is_some_and(|s| matches!(s, "}" | "fi" | "esac" | "done")))
        {
            if brace_groups
                .last()
                .is_some_and(|&certain| certain || !complete())
                && chars.as_str()[1..].chars().next().is_none_or(separator)
            {
                brace_groups.pop();
            } else if !saw_case
                && !alias_opens_group
                && !in_test
                && parentheses == 0
                && brace_groups.is_empty()
                && command_position(&tokens)
                || complete()
            {
                chars.next();
                here_doc::after_closer(source, chars.as_str(), &mut tokens, &mut pending_docs)?;
                return Ok((tokens, spans, chars.as_str()));
            }
        }
        if c == '-'
            && matches!(
                tokens.last(),
                Some(Token::Redirect(_, Target::Duplicate | Target::OutputWord))
            )
        {
            chars.next();
            tokens.push(Token::Word(LexWord {
                word: Word::Literal("-".into()),
                protected: false,
                assignment: None,
            }));
            continue;
        }
        let pattern = pattern_next.take();
        if pattern == Some(false)
            && !matches!(c, '\n' | ';' | '&' | '<' | '>' | ')')
            && chars
                .as_str()
                .strip_prefix("]]")
                .is_none_or(|rest| !rest.chars().next().is_none_or(separator))
        {
            let mut word = WordBuilder::default();
            if let Some(rest) = chars.as_str().strip_prefix('~') {
                let end = rest
                    .find(['/', ' ', '\t', '\n', ';', '&', '<', '>'])
                    .unwrap_or(rest.len());
                if valid_tilde_user(&rest[..end]) {
                    word.part(Part::Tilde(format!("~{}", &rest[..end])));
                    chars = rest[end..].chars();
                }
            }
            pattern_parts(&mut chars, &mut word, None)?;
            tokens.push(Token::Word(LexWord {
                word: word.finish(),
                protected: false,
                assignment: None,
            }));
            continue;
        }
        let extended = pattern == Some(true) || super::READ_OPTIONS.get().extglob;
        if c == '#' && super::READ_OPTIONS.get().comments {
            let rest = chars.as_str();
            chars = rest[rest.find('\n').unwrap_or(rest.len())..].chars();
            continue;
        }
        if separator(c) && !process_start(chars.as_str()) {
            chars.next();
            if substitution
                && c == ')'
                && saw_case
                && closes_case_pattern(&tokens, parentheses == 0 && !in_test)
            {
                tokens.push(Token::RightParen);
                continue;
            }
            if substitution && c == ')' && parentheses == 0 {
                // A case pattern can end with an unmatched right parenthesis.
                // Ask the grammar only for substitutions containing a case word.
                let inner_closer = (saw_case || alias_opens_group)
                    && matches!(
                        probe_list(&tokens, &spans, &source[..offset]),
                        Err(Error::Incomplete(
                            Incomplete::CasePattern | Incomplete::Subshell
                        ))
                    );
                if !inner_closer {
                    here_doc::after_closer(source, chars.as_str(), &mut tokens, &mut pending_docs)?;
                    return Ok((tokens, spans, chars.as_str()));
                }
            }
            if matches!(c, '<' | '>' | ';' | '|' | '&' | '(') {
                chars = joined(chars.as_str()).chars();
            }
            if c == '<' && chars.as_str().starts_with('<') {
                here_doc::redirect(&mut chars, 0, &mut tokens, &mut pending_docs)?;
                continue;
            }
            let token = if c == '\n' {
                #[cfg(target_os = "macos")]
                if large_script && tokens.len() >= super::MAX_CACHED_TOKENS {
                    large_script = false;
                    if chars.as_str().len() >= 16 * 1024 {
                        reserve_large_script_tokens(&mut tokens, &mut spans);
                    }
                }
                here_doc::skip(&mut chars);
                if !pending_docs.is_empty() {
                    // The interactive reader must discard a malformed command
                    // before prompting for the body of its pending document.
                    if super::READ_OPTIONS.get().interactive
                        && !final_input
                        && chars.as_str().is_empty()
                        && !substitution
                        && !brace_substitution
                        && let Err(error @ Error::Invalid(_)) =
                            probe_list(&tokens, &spans, &source[..offset])
                    {
                        return Err(error);
                    }
                    here_doc::collect(
                        source.len(),
                        &mut chars,
                        &mut tokens,
                        &mut pending_docs,
                        final_input,
                        if parentheses == 0 {
                            compact
                        } else {
                            CompactClose::Disabled
                        },
                    )?;
                }
                Token::Newline
            } else {
                operator(c, &mut chars, in_test, &mut parentheses, &mut array_level)?
            };
            if batch
                && c == '\n'
                && tokens.len() >= 512
                && !in_test
                && parentheses == 0
                && array_level.is_none()
            {
                tokens.push(token);
                spans.resize(
                    tokens.len(),
                    (token_start, source.len() - chars.as_str().len()),
                );
                return Ok((tokens, spans, chars.as_str()));
            }
            tokens.push(token);
            continue;
        }
        let start = chars.as_str();
        if in_test
            && !substitution
            && let Some(raw) = start.get(..2)
            && start
                .as_bytes()
                .get(2)
                .is_none_or(|&b| matches!(b, b' ' | b'\t' | b'\n' | b';' | b')' | b'&' | b'|'))
        {
            let op = match raw {
                "==" => Some("=="),
                "!=" => Some("!="),
                "=~" => Some("=~"),
                "]]" => Some("]]"),
                "-n" => Some("-n"),
                "-z" => Some("-z"),
                _ => None,
            };
            if let Some(op) = op {
                match op {
                    "==" | "!=" if test_binary_position(&tokens, test_opener) => {
                        pattern_next = Some(true)
                    }
                    "=~" if test_binary_position(&tokens, test_opener) => {
                        pattern_next = Some(false)
                    }
                    "]]" => in_test = false,
                    _ => {}
                }
                tokens.push(Token::Reserved(op));
                chars = start[2..].chars();
                continue;
            }
        }
        let token = scan_word(
            &mut chars,
            c,
            &tokens,
            &mut previous_assignment,
            array_level == Some(parentheses),
            final_input,
            extended,
        )?;
        let Some(token) = token else {
            continue;
        };
        let Token::Word(LexWord {
            word,
            protected,
            assignment,
        }) = token
        else {
            // A following `)` or `|` makes a reserved word a case pattern.
            let pattern_delim = chars
                .as_str()
                .trim_start_matches([' ', '\t'])
                .starts_with([')', '|']);
            if brace_substitution && matches!(token, Token::Reserved("{")) && !pattern_delim {
                let certain = !in_test
                    && !alias_opens_group
                    && !saw_case
                    && (command_position(&tokens)
                        || matches!(tokens.as_slice(), [prefix @ .., Token::Reserved("for"), Token::Arithmetic(_)]
                        if command_position(prefix))
                        || matches!(tokens.as_slice(), [prefix @ .., Token::Reserved("function"), name]
                        if name.keyword().is_some_and(is_identifier) && command_position(prefix)));
                brace_groups.push(certain);
            }
            if matches!(token, Token::Reserved("case"))
                && (substitution || brace_substitution && case_may_open(&tokens))
            {
                saw_case = true;
                if brace_substitution && !pattern_delim && command_position(&tokens) {
                    open_cases += 1;
                } else if brace_substitution {
                    saw_case_alias = true;
                }
            } else if brace_substitution
                && matches!(token, Token::Reserved("esac"))
                && !pattern_delim
                // Only an explicit arm terminator disambiguates this fast
                // path. In arguments, arrays and [[ ... ]] esac can be data.
                // Leave omitted terminators to the grammar probe.
                && matches!(tokens.last(), Some(Token::EndArm(_)))
            {
                if open_cases > 0 {
                    open_cases -= 1;
                    if open_cases == 0 && !saw_case_alias {
                        saw_case = false;
                    }
                } else {
                    saw_case_alias = true;
                }
            }
            tokens.push(token);
            continue;
        };
        // In `2>&1>file` the digits are the target of `>&`, as in Bash's
        // `>&` NUMBER rule, not the descriptor of the following redirection.
        if !protected && matches!(chars.peek(), Some('<' | '>')) {
            let literal = &start[..start.len() - chars.as_str().len()];
            let fd = if let Some(name) = literal
                .strip_prefix('{')
                .and_then(|s| s.strip_suffix('}'))
                .filter(|s| crate::Session::valid_reference_target(s))
            {
                tokens.push(Token::DescriptorName(name.into()));
                Some(0)
            } else if matches!(
                tokens.last(),
                Some(Token::Redirect(_, Target::Duplicate | Target::OutputWord))
            ) {
                None
            } else {
                word.as_literal().and_then(|s| descriptor(s).ok())
            };
            if let Some(fd) = fd {
                let op = chars.next().unwrap();
                chars = joined(chars.as_str()).chars();
                if op == '<' && chars.as_str().starts_with('<') {
                    here_doc::redirect(&mut chars, fd, &mut tokens, &mut pending_docs)?;
                } else {
                    tokens.push(redirect(&mut chars, op, fd)?);
                }
                continue;
            }
        }
        if !protected {
            match word.as_literal() {
                Some("[[") if !in_test && command_position(&tokens) => {
                    test_opener = tokens.len();
                    in_test = true;
                }
                Some("]]") => in_test = false,
                Some("=~") if in_test && test_binary_position(&tokens, test_opener) => {
                    pattern_next = Some(false)
                }
                Some("=" | "==" | "!=")
                    if in_test && test_binary_position(&tokens, test_opener) =>
                {
                    pattern_next = Some(true)
                }
                _ => {}
            }
        }
        if (substitution || brace_substitution)
            && !protected
            && let Some(name) = word.as_literal()
        {
            if name == "case" && (substitution || case_may_open(&tokens)) {
                saw_case = true;
                saw_case_alias = true;
            }
            if let Some(replacement) = sub_aliases.get(name) {
                let alias_case = command_position(&tokens)
                    && replacement
                        .trim_start_matches([' ', '\t', '\n'])
                        .strip_prefix("case")
                        .is_some_and(|tail| tail.chars().next().is_none_or(separator));
                saw_case |= alias_case;
                saw_case_alias |= alias_case;
                alias_opens_group |= (replacement.contains('(')
                    || brace_substitution && replacement.contains('{'))
                    && command_position(&tokens);
            }
        }
        let begins_array = assignment.is_some_and(|length| {
            if !chars.as_str().starts_with('(') {
                return false;
            }
            let raw = &start[..start.len() - chars.as_str().len()];
            raw.len() == length.get() + 1
                || raw.contains("\\\n")
                    && raw.split("\\\n").map(str::len).sum::<usize>() == length.get() + 1
        });
        tokens.push(Token::Word(LexWord {
            word,
            protected,
            assignment,
        }));
        if begins_array {
            chars.next();
            parentheses += 1;
            array_level = Some(parentheses);
            tokens.push(Token::ArrayStart);
        }
    }
    here_doc::collect(
        source.len(),
        &mut chars,
        &mut tokens,
        &mut pending_docs,
        final_input,
        if parentheses == 0 {
            compact
        } else {
            CompactClose::Disabled
        },
    )?;
    if substitution
        && saw_case
        && matches!(
            tokens.iter().rev().find(|t| !matches!(t, Token::Newline)),
            Some(Token::EndArm(_))
        )
    {
        return Err(Error::Incomplete(Incomplete::CompoundEnd("esac", 0)));
    }
    if substitution || brace_substitution {
        return Err(Error::incomplete_message(
            "unterminated command substitution",
        ));
    }
    spans.resize(tokens.len(), (token_start, source.len()));
    Ok((tokens, spans, ""))
}
