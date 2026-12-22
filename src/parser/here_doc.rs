use super::lexer::{LexWord, Token, backquote, separator};
use super::{Error, Target};
use crate::word::{Word, WordBuilder};
use std::str::Chars;

#[derive(Debug)]
pub struct HereDocHint {
    delimiter: String,
    quoted: bool,
    strip_tabs: bool,
    continued: bool,
    compact: CompactClose,
}

fn continues(line: &str) -> bool {
    line.as_bytes()
        .iter()
        .rev()
        .take_while(|&&b| b == b'\\')
        .count()
        % 2
        == 1
}

impl HereDocHint {
    pub(crate) fn in_substitution(&self) -> bool {
        self.compact != CompactClose::Disabled
    }

    // The ordinary reader must resume directly after a compact end when
    // there is no later exact delimiter. Check the remaining source once,
    // without executing it or folding later commands into this parse.
    pub(crate) fn exact_ahead(
        &mut self,
        mut source: impl std::io::BufRead,
    ) -> std::io::Result<bool> {
        let mut line = Vec::new();
        let delimiter = self.delimiter.as_bytes();
        loop {
            let start = line.len();
            if source.read_until(b'\n', &mut line)? == 0 {
                return Ok(false);
            }
            if line.last() == Some(&b'\n') {
                line.pop();
                if !self.quoted
                    && line[start..]
                        .iter()
                        .rev()
                        .take_while(|&&c| c == b'\\')
                        .count()
                        % 2
                        == 1
                {
                    line.pop();
                    continue;
                }
            }
            if line == delimiter
                || self.strip_tabs
                    && line
                        .iter()
                        .skip_while(|&&c| c == b'\t')
                        .copied()
                        .eq(delimiter.iter().copied())
            {
                // Do not recheck every compact-looking body line.
                self.compact = CompactClose::Disabled;
                return Ok(true);
            }
            line.clear();
        }
    }

    /// Whether the line can be a delimiter with the parenthesis that ends a
    /// substitution around the document. A body fragment does not see it.
    pub(crate) fn may_close_group(&self, line: &str) -> bool {
        line.trim_end_matches('\n') != self.delimiter
            && !(self.strip_tabs
                && line.trim_start_matches('\t').trim_end_matches('\n') == self.delimiter)
            && line.contains(')')
            && (self.continued
                || line
                    .trim_start_matches('\t')
                    .starts_with(self.delimiter.as_str()))
    }

    /// A continued logical line may assemble its delimiter from multiple reads.
    /// A suffix hit triggers the authoritative parser comparison.
    pub fn may_finish(&mut self, physical: &str) -> bool {
        let line = physical.strip_suffix('\n').unwrap_or(physical);
        let previous = self.continued;
        self.continued = !self.quoted && physical.ends_with('\n') && continues(line);
        if self.continued && (self.compact == CompactClose::Disabled || !line.contains(')')) {
            return false;
        }
        if !previous && line == self.delimiter {
            return true;
        }
        let line = if self.strip_tabs {
            line.trim_start_matches('\t')
        } else {
            line
        };
        if previous {
            self.delimiter.ends_with(line)
                || self.compact != CompactClose::Disabled && line.contains(')')
        } else {
            self.delimiter == line
                || self.compact != CompactClose::Disabled
                    && line.strip_prefix(self.delimiter.as_str()) == Some(")")
        }
    }
}

pub(super) struct Pending {
    origin: usize,
    index: usize,
    delimiter: String,
    quoted: bool,
    strip_tabs: bool,
}

pub(super) fn redirect(
    chars: &mut Chars<'_>,
    fd: i32,
    tokens: &mut Vec<Token>,
    pending: &mut Vec<Pending>,
) -> Result<(), Error> {
    chars.next();
    *chars = super::lexer::joined(chars.as_str()).chars();
    if chars.as_str().starts_with('<') {
        chars.next();
        tokens.push(Token::Redirect(fd, Target::HereString));
        return Ok(());
    }
    let strip_tabs = chars.as_str().starts_with('-');
    if strip_tabs {
        chars.next();
    }
    loop {
        *chars = super::lexer::joined(chars.as_str()).chars();
        if !matches!(chars.clone().next(), Some(' ' | '\t')) {
            break;
        }
        chars.next();
    }
    if chars.as_str().starts_with("\\\n") && chars.as_str().trim_start_matches("\\\n").is_empty() {
        return Err(Error::incomplete_message(
            "continued here-document operator",
        ));
    }
    let origin = chars.as_str().as_ptr().addr();
    let (delimiter, quoted) = delimiter(chars, super::READ_OPTIONS.get().comments, true)?;
    tokens.push(Token::Redirect(fd, Target::HereDoc { expand: !quoted }));
    pending.push(Pending {
        origin,
        index: tokens.len(),
        delimiter,
        quoted,
        strip_tabs,
    });
    tokens.push(body_token(String::new()));
    Ok(())
}

// Display-only use of quote removal and body boundaries. An elaborate delimiter
// can invoke the nested shell parser; leave that unfinished draft undecorated.
pub(crate) struct DraftHereDoc(Pending);

impl DraftHereDoc {
    pub(crate) fn parse(source: &str, strip_tabs: bool, comments: bool) -> Option<(Self, usize)> {
        let mut chars = source.chars();
        let (delimiter, quoted) = delimiter(&mut chars, comments, false).ok()?;
        Some((
            Self(Pending {
                origin: 0,
                index: 0,
                quoted,
                delimiter,
                strip_tabs,
            }),
            source.len() - chars.as_str().len(),
        ))
    }

    pub(crate) fn skip_body(&self, source: &str) -> Option<usize> {
        let mut chars = source.chars();
        body(&mut chars, &self.0, false, CompactClose::Disabled).ok()?;
        Some(source.len() - chars.as_str().len())
    }
}

fn body_token(body: String) -> Token {
    Token::Word(LexWord {
        word: Word::Literal(body),
        protected: true,
        assignment: None,
    })
}

// Quote removal is applied to the spelling of the complete word. Quotes in
// grouped syntax affect its lexical extent before this flat removal pass.
fn marker_spelling(source: &str, remove: bool) -> Result<String, Error> {
    let mut marker = String::with_capacity(source.len());
    let mut chars = source.chars();
    let mut quote = None;
    let mut backquoted = false;
    let mut quoted_parameters = Vec::new();
    while let Some(c) = chars.next() {
        match c {
            '\\' if quote != Some('\'') => {
                if let Some(next) = chars.next() {
                    if next == '\n' {
                        continue;
                    }
                    if !remove || quote == Some('"') && !matches!(next, '$' | '`' | '"' | '\\') {
                        marker.push(c);
                    }
                    marker.push(next);
                } else {
                    marker.push(c);
                }
            }
            '$' if !backquoted && quote == Some('"') && chars.as_str().starts_with('{') => {
                chars.next();
                let operator = chars
                    .as_str()
                    .trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
                quoted_parameters.push(operator.starts_with(['#', '%', '/', '^', ',']));
                marker.push_str("${");
            }
            '}' if quote == Some('"') && !quoted_parameters.is_empty() => {
                quoted_parameters.pop();
                marker.push(c);
            }
            '$' if !backquoted
                && quote == Some('"')
                && chars.as_str().starts_with('\'')
                && let Some(&pattern) = quoted_parameters.last()
                && (pattern || super::READ_OPTIONS.get().extquote) =>
            {
                chars.next();
                let value = super::ansi::quoted(&mut chars)?;
                if pattern {
                    crate::word::quote::push_single_quote(&mut marker, &value);
                } else {
                    marker.push_str(&value);
                }
            }
            '$' if !backquoted && quote.is_none() && chars.as_str().starts_with('\'') => {
                chars.next();
                let value = super::ansi::quoted(&mut chars)?;
                if remove {
                    marker.push_str(&value);
                } else {
                    crate::word::quote::push_single_quote(&mut marker, &value);
                }
            }
            '$' if !backquoted && quote.is_none() && chars.as_str().starts_with('"') => {}
            '`' if quote != Some('\'') => {
                backquoted = !backquoted;
                marker.push(c);
            }
            '\'' | '"' if quote.is_none() || quote == Some(c) => {
                quote = if quote.is_none() { Some(c) } else { None };
                if !remove {
                    marker.push(c);
                }
            }
            _ => marker.push(c),
        }
    }
    Ok(marker)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CompactClose {
    Disabled,
    Bare,
    DoubleQuoted,
}

thread_local! {
    // Retain a confirmed fallback while reparsing its enclosing command.
    pub(crate) static CONFIRMED_COMPACT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    // Commands read from standard input share the rest of it with `read`.
    pub(crate) static SHARED_INPUT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

impl CompactClose {
    fn suffix<'a>(self, line: &'a str, delimiter: &str) -> Option<&'a str> {
        if self == Self::Disabled {
            return None;
        }
        let rest = line.strip_prefix(delimiter)?;
        let tail = rest.trim_start_matches([' ', '\t']);
        // A close with more text is confirmed only at the end of the input. On
        // a shared input that would run lines meant for `read` as commands.
        (rest == ")"
            || self == Self::DoubleQuoted && rest == ")\""
            || tail.starts_with(')') && !SHARED_INPUT.get())
        .then_some(tail)
    }
}

// A here-document delimiter undergoes quote removal, but no expansion. Nested
// command syntax can contain separators that still belong to the same word.
fn delimiter(chars: &mut Chars<'_>, comments: bool, nested: bool) -> Result<(String, bool), Error> {
    let start = chars.as_str();
    let plain = super::lexer::plain_prefix(start);
    let rest = &start[plain..];
    if plain != 0
        && rest.chars().next().is_none_or(separator)
        && !rest.starts_with("<(")
        && !rest.starts_with(">(")
    {
        *chars = rest.chars();
        return Ok((start[..plain].to_owned(), false));
    }
    let mut text = String::new();
    let mut quoted = false;
    let mut grouped = false;
    let mut started = false;
    let mut quote = None;
    while let Some(c) = chars.clone().next() {
        let process = quote.is_none()
            && (chars.as_str().starts_with("<(") || chars.as_str().starts_with(">("));
        if quote.is_none() && (separator(c) && !process || !started && c == '#' && comments) {
            break;
        }
        chars.next();
        match c {
            '\'' | '"' if quote.is_none() => {
                quote = Some(c);
                quoted = true;
            }
            _ if quote == Some(c) => quote = None,
            '\\' if quote != Some('\'') => {
                let next = chars.next().ok_or(Error::incomplete_message(
                    "unfinished here-document delimiter",
                ))?;
                if next == '\n' {
                    continue;
                }
                if quote == Some('"') && !matches!(next, '$' | '`' | '"' | '\\') {
                    text.push('\\');
                }
                text.push(next);
                quoted = true;
            }
            '$' if quote.is_none() && chars.as_str().starts_with('\'') => {
                chars.next();
                text.push_str(&super::ansi::quoted(chars)?);
                quoted = true;
            }
            '$' if quote.is_none() && chars.as_str().starts_with('"') => {
                // The following quote delimits the localized string.
            }
            '$' if quote != Some('\'') && chars.as_str().starts_with(['(', '{', '[']) => {
                if !nested {
                    return Err(Error::Invalid("nested delimiter"));
                }
                grouped = true;
                super::lexer::dollar(chars, &mut WordBuilder::default(), false)?;
            }
            _ if process => {
                if !nested {
                    return Err(Error::Invalid("nested delimiter"));
                }
                grouped = true;
                chars.next();
                super::lexer::nested_program(chars)?;
            }
            '@' | '+' | '?' | '!' | '*'
                if quote.is_none()
                    && super::READ_OPTIONS.get().extglob
                    && chars.as_str().starts_with('(') =>
            {
                if !nested {
                    return Err(Error::Invalid("nested delimiter"));
                }
                grouped = true;
                super::lexer::pattern_parts(chars, &mut WordBuilder::default(), Some(c))?;
            }
            '`' if quote != Some('\'') => {
                grouped = true;
                text.push(c);
                loop {
                    let ch = chars.next().ok_or(Error::incomplete_message(
                        "unterminated backquote in here-document delimiter",
                    ))?;
                    text.push(ch);
                    if ch == '`' {
                        break;
                    }
                    if ch == '\\'
                        && let Some(escaped) = chars.next()
                    {
                        text.push(escaped);
                    }
                }
            }
            _ => text.push(c),
        }
        started = true;
    }
    if quote.is_some() {
        return Err(Error::incomplete_message(
            "unterminated here-document delimiter",
        ));
    }
    if !started {
        return Err(Error::Invalid("expected a here-document delimiter"));
    }
    if grouped {
        text = marker_spelling(&start[..start.len() - chars.as_str().len()], quoted)?;
    }
    Ok((text, quoted))
}

// An early substitution closer can place a here-document body after its
// surrounding word. Keep physical ranges only until the outer lexer returns.
#[derive(Clone, Copy)]
struct BodyRange {
    start: usize,
    len: usize,
    header: usize,
    closer: usize,
}

thread_local! {
    static INPUT: std::cell::Cell<Option<(usize, usize, bool)>> = const { std::cell::Cell::new(None) };
    static RANGES: std::cell::RefCell<Vec<BodyRange>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn warn(origin: usize, message: std::fmt::Arguments<'_>) {
    if WARNING_START.get().is_some() {
        WARNINGS.with_borrow_mut(|warnings| warnings.push((origin, message.to_string())));
    } else {
        diagnostic!("warning: {message}");
    }
}

thread_local! {
    static WARNINGS: std::cell::RefCell<Vec<(usize, String)>> = const { std::cell::RefCell::new(Vec::new()) };
    static WARNING_START: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

// An incomplete read or a discarded lookahead can encounter the same physical
// here-document again. Only the selected read publishes its warnings.
pub(crate) struct ReadWarnings {
    outer: Option<usize>,
    start: usize,
}

impl ReadWarnings {
    pub(crate) fn begin() -> Self {
        let start = WARNINGS.with_borrow(Vec::len);
        Self {
            start,
            outer: WARNING_START.replace(Some(start)),
        }
    }

    pub(crate) fn pending(&self) -> bool {
        WARNINGS.with_borrow(|warnings| warnings.len() > self.start)
    }

    pub(crate) fn reset(&self) {
        WARNINGS.with_borrow_mut(|warnings| warnings.truncate(self.start));
    }

    pub(crate) fn accept(mut self) {
        WARNINGS.with_borrow_mut(|warnings| {
            if self.outer.is_none() {
                for (_, warning) in warnings.drain(self.start..) {
                    diagnostic!("warning: {warning}");
                }
            }
            self.start = warnings.len();
        });
    }
}

impl Drop for ReadWarnings {
    fn drop(&mut self) {
        self.reset();
        WARNING_START.set(self.outer);
    }
}

// Keep warnings from before a joined alias with the new source. The lexer
// will rediscover any surviving redirections in its replacement suffix.
pub(super) fn rewrite_warnings(
    old: std::ops::Range<usize>,
    new_origin: &dyn Fn(usize) -> Option<usize>,
) {
    if let Some(start) = WARNING_START.get() {
        WARNINGS.with_borrow_mut(|warnings| {
            warnings
                .extract_if(start.., |(origin, _)| {
                    if !old.contains(origin) {
                        return false;
                    }
                    if let Some(new) = new_origin(*origin - old.start) {
                        *origin = new;
                        false
                    } else {
                        true
                    }
                })
                .for_each(drop);
        });
    }
}

pub(super) fn with_remapped<T>(temp: &str, real: &str, f: impl FnOnce() -> T) -> T {
    let ts = temp.as_ptr().addr();
    let te = ts + temp.len();
    let rs = real.as_ptr().addr();
    let final_input = INPUT.get().is_none_or(|(_, _, f)| f);
    let previous = INPUT.replace(Some((ts, te, final_input)));
    let saved = RANGES.take();
    struct Guard {
        previous: Option<(usize, usize, bool)>,
        saved: Vec<BodyRange>,
        ts: usize,
        te: usize,
        rs: usize,
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            let added = RANGES.replace(std::mem::take(&mut self.saved));
            INPUT.set(self.previous);
            let map_ptr = |p: usize| {
                if self.ts <= p && p <= self.te {
                    self.rs + (p - self.ts)
                } else {
                    p
                }
            };
            RANGES.with_borrow_mut(|ranges| {
                for mut r in added {
                    if self.ts <= r.start && r.start + r.len <= self.te {
                        r.start = self.rs + (r.start - self.ts);
                        r.header = map_ptr(r.header);
                        r.closer = map_ptr(r.closer);
                        ranges.push(r);
                    }
                }
            });
            rewrite_warnings(self.ts..self.te, &|off| Some(self.rs + off));
        }
    }
    let _guard = Guard {
        previous,
        saved,
        ts,
        te,
        rs,
    };
    f()
}

pub(super) struct Scan {
    previous: Option<(usize, usize, bool)>,
    ranges: Option<Vec<BodyRange>>,
}
impl Scan {
    pub(super) fn enter(source: &str, final_input: bool) -> Self {
        let start = source.as_ptr().addr();
        let end = start + source.len();
        let previous = INPUT.get();
        let ranges = if previous.is_some_and(|(a, b, _)| a <= start && end <= b) {
            None
        } else {
            INPUT.set(Some((start, end, final_input)));
            Some(RANGES.take())
        };
        Self { previous, ranges }
    }
}
impl Drop for Scan {
    fn drop(&mut self) {
        if let Some(ranges) = self.ranges.take() {
            INPUT.set(self.previous);
            RANGES.replace(ranges);
        }
    }
}

pub(super) fn preserve(body: &str, header: usize, closer: usize) {
    let start = body.as_ptr().addr();
    let range = BodyRange {
        start,
        len: body.len(),
        header,
        closer,
    };
    RANGES.with_borrow_mut(
        |ranges| match ranges.binary_search_by_key(&start, |r| r.start) {
            Ok(i) => ranges[i] = range,
            Err(i) => ranges.insert(i, range),
        },
    );
}

pub(super) fn skip(chars: &mut Chars<'_>) {
    RANGES.with_borrow(|ranges| {
        let first = ranges.partition_point(|r| r.start < chars.as_str().as_ptr().addr());
        for &BodyRange { start, len, .. } in &ranges[first..] {
            let at = chars.as_str().as_ptr().addr();
            if start > at {
                break;
            }
            if start == at {
                let Some(rest) = chars.as_str().get(len..) else {
                    break;
                };
                *chars = rest.chars();
            }
        }
    });
}

fn ends_at_eof(source: &str) -> bool {
    INPUT.get().is_some_and(|(_, end, final_input)| {
        final_input && end == source.as_ptr().addr() + source.len()
    })
}

thread_local! { static OUTER_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

pub(super) fn outer_reads() -> usize {
    OUTER_READS.get()
}

pub(super) fn after_closer(
    source: &str,
    after: &str,
    tokens: &mut [Token],
    pending: &mut Vec<Pending>,
) -> Result<(), Error> {
    if pending.is_empty() {
        return Ok(());
    }
    OUTER_READS.set(OUTER_READS.get().wrapping_add(1));
    let final_input = ends_at_eof(source);
    let tail = after.split_once('\n').map_or("", |(_, tail)| tail);
    let mut cursor = tail.chars();
    // The closed substitution reads its bodies before an enclosing command
    // reads its own. Only previously collected ranges advance this cursor.
    skip(&mut cursor);
    let start = cursor.as_str();
    let count = pending.len();
    let header = pending[0].origin;
    warn(
        pending[0].origin,
        format_args!("command substitution: {count} unterminated here-document(s)"),
    );
    collect(
        source.len(),
        &mut cursor,
        tokens,
        pending,
        final_input,
        CompactClose::Disabled,
    )?;
    let consumed = start.len() - cursor.as_str().len();
    if consumed > 0 {
        preserve(&start[..consumed], header, after.as_ptr().addr() - 1);
    }
    Ok(())
}

// Reinsert external bodies at the closer that claimed them. This lets a
// later alias read parse even nested substitutions without repeating warnings.
pub(super) fn complete_source(nested: &str, source: &str) -> Option<String> {
    let base = nested.as_ptr().addr();
    let end = base + source.len();
    RANGES.with_borrow(|ranges| {
        let mut external: Vec<_> = ranges
            .iter()
            .filter(|r| {
                (base..end).contains(&r.header)
                    && (base..=end).contains(&r.closer)
                    && r.start >= end
                    && r.start + r.len <= base + nested.len()
            })
            .collect();
        if external.is_empty() {
            return None;
        }
        external.sort_by_key(|r| r.closer);
        let mut complete = String::new();
        let mut from = 0;
        for range in external {
            let closer = range.closer - base;
            complete.push_str(&source[from..closer]);
            if !complete.ends_with('\n') {
                complete.push('\n');
            }
            let at = range.start - base;
            complete.push_str(&nested[at..at + range.len]);
            from = closer;
        }
        complete.push_str(&source[from..]);
        Some(complete)
    })
}

fn body(
    chars: &mut Chars<'_>,
    doc: &Pending,
    final_input: bool,
    compact: CompactClose,
) -> Result<(String, bool), Error> {
    let mut body = String::new();
    let mut unterminated = false;
    if doc.quoted && !doc.strip_tabs {
        // Literal lines have no continuation or tab processing. Retain their
        // source span and copy once, after finding the candidate delimiter.
        let source = chars.as_str();
        let mut bytes = 0;
        for line in source.split_inclusive('\n') {
            let text = line.strip_suffix('\n').unwrap_or(line);
            if text == doc.delimiter || compact.suffix(text, &doc.delimiter).is_some() {
                break;
            }
            bytes += line.len();
        }
        if bytes < source.len() || final_input {
            body.push_str(&source[..bytes]);
            if bytes != 0 && !body.ends_with('\n') {
                body.push('\n');
            }
        }
        *chars = source[bytes..].chars();
    }
    let mut continued = String::new();
    let mut was_continued = false;
    let mut quoted_fallback = None;
    let closer = loop {
        let remaining = chars.as_str();
        if remaining.is_empty() {
            if !(final_input || quoted_fallback.is_some() && CONFIRMED_COMPACT.get()) {
                return Err(Error::HereDoc(HereDocHint {
                    delimiter: doc.delimiter.clone(),
                    quoted: doc.quoted,
                    strip_tabs: doc.strip_tabs,
                    continued: was_continued,
                    compact,
                }));
            }
            if let Some((length, cursor)) = quoted_fallback {
                body.truncate(length);
                break Some(cursor);
            }
            warn(
                doc.origin,
                format_args!(
                    "here-document reached end of input (wanted '{}')",
                    doc.delimiter
                ),
            );
            if !continued.is_empty() {
                body.push_str(&continued);
                body.push('\n');
            }
            unterminated = true;
            break None;
        }
        let (physical, rest) = remaining.split_once('\n').unwrap_or((remaining, ""));
        *chars = rest.chars();
        let continuation = !doc.quoted && remaining.len() > physical.len() && continues(physical);
        was_continued = continuation;
        let fragment = if continuation {
            &physical[..physical.len() - 1]
        } else {
            physical
        };
        let joined = !continued.is_empty();
        let line = if joined {
            continued.push_str(fragment);
            &continued
        } else {
            fragment
        };
        if !continuation && line == doc.delimiter {
            break None;
        }
        let line = if doc.strip_tabs {
            line.trim_start_matches('\t')
        } else {
            line
        };
        if !continuation
            && let Some(closer) = compact.suffix(line, &doc.delimiter)
            && closer.len() <= fragment.len()
        {
            let cursor = &remaining[fragment.len() - closer.len()..];
            // On a shared stream read must still be able to consume the
            // next line. A file or command string can wait for an exact end.
            if closer == ")" && line.len() == doc.delimiter.len() + 1 && SHARED_INPUT.get() {
                break Some(cursor);
            }
            // A later complete delimiter makes this line body data. Preserve
            // the cursor so an EOF fallback can replay the text after it.
            quoted_fallback.get_or_insert((body.len(), cursor));
        }
        if continuation {
            if !joined {
                continued.push_str(fragment);
            }
            continue;
        }
        if line == doc.delimiter {
            break None;
        }
        body.push_str(line);
        if doc.quoted || remaining.len() != physical.len() || !continues(physical) {
            body.push('\n');
        }
        continued.clear();
    };
    if let Some(cursor) = closer {
        *chars = cursor.chars();
        warn(
            doc.origin,
            format_args!(
                "here-document ended at command substitution (wanted '{}')",
                doc.delimiter
            ),
        );
    }
    Ok((body, unterminated))
}

pub(super) fn collect(
    source_len: usize,
    chars: &mut Chars<'_>,
    tokens: &mut [Token],
    pending: &mut Vec<Pending>,
    final_input: bool,
    compact: CompactClose,
) -> Result<(), Error> {
    if pending.is_empty() {
        return Ok(());
    }
    let final_input = final_input || ends_at_eof(chars.as_str());
    let count = pending.len();
    for (i, doc) in pending.drain(..).enumerate() {
        skip(chars);
        let source = chars.as_str();
        let start = source_len - source.len();
        let (text, unterminated) = body(
            chars,
            &doc,
            final_input,
            if i + 1 == count {
                compact
            } else {
                CompactClose::Disabled
            },
        )?;
        let raw = &source[..source.len() - chars.as_str().len()];
        let closing = unterminated.then(|| {
            // The text appended to `raw` so the delimiter starts its own line.
            // A continued last line takes an empty line; a final backslash
            // with no newline was body data, so it is escaped instead.
            let (last, newline) = raw
                .strip_suffix('\n')
                .map_or((raw, raw.is_empty()), |last| (last, true));
            let gap = match (!doc.quoted && continues(last), newline) {
                (true, true) | (false, false) => "\n",
                (true, false) => "\\\n",
                (false, true) => "",
            };
            format!("{gap}{}\n", doc.delimiter).into()
        });
        let extent = super::lexer::HereExtent {
            start,
            end: start + raw.len(),
            closing,
        };
        tokens[doc.index] = Token::HereBody(text, extent);
    }
    skip(chars);
    Ok(())
}

pub(crate) fn expansion_string(source: &str) -> Result<Word, Error> {
    let mut result = WordBuilder::default();
    let mut chars = source.chars();
    loop {
        let rest = chars.as_str();
        let Some(idx) = rest.find(['$', '`', '\\']) else {
            result.literal(rest);
            break;
        };
        result.literal(&rest[..idx]);
        chars = rest[idx..].chars();
        match chars.next().unwrap() {
            '$' => super::lexer::dollar_heredoc(&mut chars, &mut result)?,
            '`' => backquote(&mut chars, &mut result, super::READ_OPTIONS.get().posix)?,
            '\\' => match chars.clone().next() {
                Some('$' | '`' | '\\') => result.push(chars.next().unwrap()),
                Some('\n') => {
                    chars.next();
                }
                _ => result.push('\\'),
            },
            _ => unreachable!(),
        }
    }
    Ok(result.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::{Command, parse, parse_final};

    fn redirects(source: &str) -> Vec<(Target, Word)> {
        let Command::Pipeline(pipeline) = parse(source).unwrap().remove(0).command else {
            panic!()
        };
        pipeline
            .into_vec()
            .remove(0)
            .redirects
            .into_iter()
            .map(|r| (r.target, r.word))
            .collect()
    }

    #[test]
    fn consumes_multiple_delimiters_in_source_order() {
        let docs = redirects("cat <<-A 0<<'B C' ; echo next\n\tfirst\n\tA\n\tsecond $x\nB C");
        assert_eq!(docs[0].0, Target::HereDoc { expand: true });
        assert_eq!(docs[0].1.as_literal(), Some("first\n"));
        assert_eq!(docs[1].0, Target::HereDoc { expand: false });
        assert_eq!(docs[1].1.as_literal(), Some("\tsecond $x\n"));
    }

    #[test]
    fn joins_unquoted_continuations_before_tab_stripping_and_marker_test() {
        let docs = redirects("cat <<-END\n\tfirst\\\n\tsecond\n\tE\\\nND\necho next");
        assert_eq!(docs[0].1.as_literal(), Some("first\tsecond\n"));
        let docs = redirects("cat <<'END'\nfirst\\\nEND\n");
        assert_eq!(docs[0].1.as_literal(), Some("first\\\n"));
    }

    #[test]
    fn here_string_and_here_document_eof() {
        let docs = redirects("cat <<< \"hi $x\"");
        assert_eq!(docs[0].0, Target::HereString);
        assert_eq!(
            docs[0].1.clone().scalar(&|_| Some("there".into()), &[]),
            "hi there"
        );
        assert!(matches!(parse("cat <<END\nsome\n"), Err(Error::HereDoc(_))));
        // The final read warns about the missing delimiter. Hold the warning
        // here instead of writing it to the test's stderr.
        let warnings = ReadWarnings::begin();
        let Command::Pipeline(pipeline) = parse_final("cat <<END\nsome").unwrap().remove(0).command
        else {
            panic!()
        };
        assert!(warnings.pending());
        assert_eq!(pipeline[0].redirects[0].word.as_literal(), Some("some\n"));
    }

    #[test]
    fn delays_here_doc_substitutions_until_execution() {
        parse("false && cat <<EOF\n$(\nEOF\n").unwrap();
        let text = r#"'literal quotes' "\$x" \\$x ${y:-"test"}"#;
        let words = expansion_string(text).unwrap();
        let value = words.scalar(&|s| (s == "x").then(|| "word".into()), &[]);
        assert_eq!(value, r#"'literal quotes' "$x" \word test"#);
    }
}
