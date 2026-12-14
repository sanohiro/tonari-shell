use super::lexer::{LexWord, Token};
use super::{Error, Reader, Word, is_identifier};
use crate::word::name_chars_len;

#[derive(Debug, Clone)]
pub struct Subscript<T> {
    pub index: T,
    pub append: bool,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ArrayMeta {
    pub(crate) declaration_options: Option<std::rc::Rc<Vec<String>>>,
    // A bare first word can introduce either indexed entries or associative
    // pairs. Only keep alternate spellings where those interpretations differ.
    pub(crate) pair_sources: Vec<(usize, std::rc::Rc<str>)>,
}

#[derive(Debug, Clone, Default)]
pub struct ArrayItems<W> {
    pub(crate) words: ArrayWords<W>,
    pub(crate) meta: Option<Box<ArrayMeta>>,
}

impl<W> ArrayItems<W> {
    pub(crate) fn set_declaration_options(&mut self, options: &Option<std::rc::Rc<Vec<String>>>) {
        if let Some(options) = options {
            self.meta
                .get_or_insert_with(Default::default)
                .declaration_options = Some(options.clone());
        }
    }

    pub(crate) fn take_declaration_options(&mut self) -> Option<std::rc::Rc<Vec<String>>> {
        self.meta.as_mut()?.declaration_options.take()
    }

    pub(crate) fn push_pair_source(&mut self, index: usize, source: std::rc::Rc<str>) {
        self.meta
            .get_or_insert_with(Default::default)
            .pair_sources
            .push((index, source));
    }

    pub(crate) fn take_pair_sources(&mut self) -> Vec<(usize, std::rc::Rc<str>)> {
        self.meta
            .as_mut()
            .map(|m| std::mem::take(&mut m.pair_sources))
            .unwrap_or_default()
    }

    pub(crate) fn single_plain_word(&self) -> Option<&W> {
        if self.meta.is_some() {
            return None;
        }
        match &self.words {
            ArrayWords::One(word) => Some(word),
            _ => None,
        }
    }
}

type Entry<W> = (Option<Subscript<String>>, W);

#[derive(Debug, Clone)]
pub(crate) enum ArrayWords<W> {
    One(W),
    Plain(Vec<W>),
    Subscripted(Vec<Entry<W>>),
}

impl<W> Default for ArrayWords<W> {
    fn default() -> Self {
        Self::Plain(Vec::new())
    }
}

impl<W> ArrayWords<W> {
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::One(_) => 1,
            Self::Plain(words) => words.len(),
            Self::Subscripted(words) => words.len(),
        }
    }

    pub(crate) fn starts_with_pair(&self) -> bool {
        match self {
            Self::One(_) => true,
            Self::Plain(words) => !words.is_empty(),
            Self::Subscripted(words) => words.first().is_some_and(|(i, _)| i.is_none()),
        }
    }

    fn push(&mut self, index: Option<Subscript<String>>, word: W) {
        if index.is_some()
            && let Self::Plain(words) = self
        {
            // Keep geometric growth when an explicit index follows ordinary words.
            // Reserving just len + 1 can double an almost full mixed initializer.
            let capacity = (words.len() + 1).next_power_of_two();
            let mut entries = Vec::with_capacity(capacity);
            entries.extend(std::mem::take(words).into_iter().map(|w| (None, w)));
            *self = Self::Subscripted(entries);
        }
        match self {
            Self::One(_) => unreachable!("one word followed by the closing parenthesis"),
            Self::Plain(words) => words.push(word),
            Self::Subscripted(words) => words.push((index, word)),
        }
    }

    fn finish(&mut self) {
        // Darwin can satisfy a shrinking realloc in the original malloc size
        // class. Move substantially overallocated immutable lists into a new
        // allocation while the old one is still live.
        fn fit<T>(words: &mut Vec<T>) {
            if words.capacity() - words.len() > words.capacity() / 4 {
                let mut exact = Vec::with_capacity(words.len());
                exact.append(words);
                *words = exact;
            }
        }
        match self {
            Self::Plain(words) if words.len() == 1 => *self = Self::One(words.pop().unwrap()),
            Self::Plain(words) => fit(words),
            Self::Subscripted(words) => fit(words),
            Self::One(_) => {}
        }
    }

    pub(crate) fn entries(self) -> impl Iterator<Item = Entry<W>> {
        let (one, plain, subscripted) = match self {
            Self::One(word) => (Some(word), Vec::new(), Vec::new()),
            Self::Plain(words) => (None, words, Vec::new()),
            Self::Subscripted(words) => (None, Vec::new(), words),
        };
        one.into_iter()
            .chain(plain)
            .map(|w| (None, w))
            .chain(subscripted)
    }
}

impl ArrayItems<Word> {
    pub(crate) fn indexed_words(
        self,
    ) -> impl Iterator<Item = Result<(Option<Subscript<String>>, Word), &'static str>> {
        let possible_pairs = self.words.starts_with_pair();
        self.words.entries().map(move |(index, mut word)| {
            if possible_pairs && let Some(index) = &index {
                // The lexer retained the prefix for either interpretation.
                word.remove_assignment_prefix(index.index.len() + 3 + usize::from(index.append))
                    .ok_or("invalid array assignment prefix")?;
            }
            Ok((index, word))
        })
    }
}

#[derive(Debug, Clone)]
pub enum Assignment<W> {
    Scalar(W),
    Array(Option<usize>, Box<(ArrayItems<W>, super::Location)>),
}

// Keep subscripts intact while lexing the assignment name. They are arithmetic
// expressions, and information such as whitespace belongs to that expression.
pub(super) fn indexed_prefix(source: &str) -> Option<&str> {
    let n = name_chars_len(source);
    if !source[n..].starts_with('[') || n != 0 && !is_identifier(&source[..n]) {
        return None;
    }
    let end = n + super::modifier::index_end(&source[n..]).ok()?;
    let plus = usize::from(source[end..].starts_with('+'));
    source[end + plus..]
        .starts_with('=')
        .then(|| &source[..end + plus])
}

pub(super) fn assignment_prefix(source: &str) -> Option<(std::borrow::Cow<'_, str>, usize)> {
    if let Some(prefix) = indexed_prefix(source) {
        return Some((prefix.into(), prefix.len() + 1));
    }
    let mut cursor = source;
    loop {
        cursor = &cursor[name_chars_len(cursor)..];
        let rest = super::lexer::joined(cursor);
        if rest.len() == cursor.len() {
            break;
        }
        cursor = rest;
    }
    let name = &source[..source.len() - cursor.len()];
    let end = super::modifier::index_end(cursor).ok()?;
    let subscript = &cursor[..end];
    let rest = super::lexer::joined(&cursor[end..]);
    let plus = rest.starts_with('+');
    let rest = super::lexer::joined(&rest[usize::from(plus)..]);
    let tail = rest.strip_prefix('=')?;
    let mut prefix = name.replace("\\\n", "");
    if !prefix.is_empty() && !is_identifier(&prefix) {
        return None;
    }
    prefix.push_str(subscript);
    if plus {
        prefix.push('+');
    }
    Some((prefix.into(), source.len() - tail.len()))
}

pub(crate) fn quoted_initializer(source: &str) -> Result<ArrayItems<Word>, Error> {
    if let Some(body) = source.strip_prefix('(').and_then(|s| s.strip_suffix(')'))
        && body.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/' | b' ' | b'\t')
        })
    {
        return Ok(ArrayItems {
            words: ArrayWords::Plain(
                body.split_ascii_whitespace()
                    .map(|word| Word::Literal(word.into()))
                    .collect(),
            ),
            meta: None,
        });
    }
    let (tokens, spans, _) = super::lexer::lex_initializer(source)?;
    let mut reader = Reader::new(tokens, spans, source);
    if !matches!(reader.peek(), Some(Token::LeftParen)) {
        return Err(Error::Invalid("expected array initializer"));
    }
    let items = reader.array_items::<true>()?;
    if !reader.tokens.is_empty() {
        return Err(Error::Invalid("unexpected token after array initializer"));
    }
    Ok(items)
}

fn pair_needs_source(index: Option<&str>, word: &Word) -> bool {
    use crate::word::Part;
    // The lexer kept subscript syntax verbatim and recognized RHS tildes and
    // process substitutions as assignment operands. Pair words use other rules.
    if index.is_some_and(|s| s.contains(['$', '`', '"', '\'', '\\', '<', '>'])) {
        return true;
    }
    match word {
        Word::Literal(s) => s.contains(":~") || s.starts_with('~') && s.contains(':'),
        Word::Expanded(parts) | Word::Declaration(parts) => parts.iter().any(|part| match part {
            Part::Process { .. } | Part::Tilde(_) => true,
            Part::Text(text) | Part::Pattern(text) => text.contains('~'),
            _ => false,
        }),
    }
}

impl Reader {
    pub(super) fn array_items<const COLLECT: bool>(&mut self) -> Result<ArrayItems<Word>, Error> {
        self.tokens.pop_front();
        let mut items = ArrayItems::default();
        let mut possible_pairs = true;
        'initializer: loop {
            match self.operand() {
                Some(Token::RightParen) => break,
                Some(Token::Newline) => {}
                Some(Token::Word(LexWord {
                    mut word,
                    assignment,
                    ..
                })) => {
                    if !COLLECT {
                        continue;
                    }
                    let index = assignment
                        .map(|len| {
                            word.assignment_name(len)
                                .map(str::to_owned)
                                .ok_or(Error::Invalid("invalid assignment prefix"))
                        })
                        .transpose()?
                        .filter(|k| k.starts_with('[') && (k.ends_with(']') || k.ends_with("]+")));
                    let single =
                        items.words.len() == 0 && matches!(self.peek(), Some(Token::RightParen));
                    if items.words.len() == 0 {
                        possible_pairs = index.is_none();
                    }
                    if possible_pairs && pair_needs_source(index.as_deref(), &word) {
                        let source = self.location(self.position() - 1);
                        items.push_pair_source(items.words.len(), source.text().into());
                    }
                    if !possible_pairs && let Some(name) = &index {
                        word.remove_assignment_prefix(name.len() + 1)
                            .ok_or(Error::Invalid("invalid assignment prefix"))?;
                    }
                    if single && index.is_none() {
                        items.words = ArrayWords::One(word);
                        self.tokens.pop_front();
                        return Ok(items);
                    }
                    items.words.push(
                        index.map(|s| {
                            let append = s.ends_with('+');
                            Subscript {
                                index: s[1..s.len() - 1 - usize::from(append)].into(),
                                append,
                            }
                        }),
                        word,
                    );
                }
                None => {
                    return Err(Error::incomplete_message("unfinished array assignment"));
                }
                Some(unexpected) => {
                    // Resume only after the matching closing parenthesis. A later
                    // physical line is still array text until that delimiter.
                    let mut depth = 1;
                    let mut token = Some(unexpected);
                    while let Some(current) = token {
                        match current {
                            Token::LeftParen | Token::ArrayStart => depth += 1,
                            Token::RightParen => {
                                depth -= 1;
                                if depth == 0 {
                                    self.invalid_array_end =
                                        Some(self.location(self.position() - 1).range().end);
                                    break 'initializer;
                                }
                            }
                            _ => {}
                        }
                        token = self.tokens.pop_front();
                    }
                    return Err(if self.final_input {
                        Error::ArrayToken(if self.depth > 1 { 2 } else { 1 })
                    } else {
                        Error::incomplete_message("unfinished array assignment")
                    });
                }
            }
        }
        items.words.finish();
        Ok(items)
    }
}
