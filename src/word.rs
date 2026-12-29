pub mod brace;
mod tilde;
pub(crate) use tilde::{
    account_home, account_shell, effective_user, named_home, tilde, tilde_with,
};
mod modifier;
pub(crate) mod quote;
mod replace;
use crate::parser::Statement;
use crate::pattern::{Field, quote_into};
pub use modifier::{Modification, ReplaceMode};
pub(crate) use modifier::{character_count, stored_slice, substring};
pub(crate) use replace::{literal_into, substitute};

pub(crate) const ARRAY_INDEXES_PREFIX: char = '\u{1}';
fn array_indexes_key(base: &str) -> String {
    format!("{ARRAY_INDEXES_PREFIX}{base}")
}

#[derive(Clone, Debug)]
pub enum Word {
    Literal(String),
    Expanded(WordParts),
    Declaration(WordParts),
}

// Cloning a parsed word may happen far below the stack on which it was read.
// Share the parts until expansion mutates them. Iteratively release the last
// reference so removing a stored function also uses bounded native stack.
#[derive(Clone, Debug)]
pub struct WordParts(Option<std::rc::Rc<[Part]>>);

#[cfg(all(test, target_pointer_width = "64"))]
const _: () = {
    assert!(std::mem::size_of::<WordParts>() == 16);
    assert!(std::mem::size_of::<Word>() == 24);
    assert!(std::mem::size_of::<Part>() == 32);
};

impl Drop for WordParts {
    fn drop(&mut self) {
        let Some(rc) = self.0.as_mut().and_then(std::rc::Rc::get_mut) else {
            return;
        };
        if !rc.iter().any(|p| {
            matches!(
                p,
                Part::Nested(_)
                    | Part::Alternative(_)
                    | Part::Trim(_)
                    | Part::Modify(_)
                    | Part::Substitution { .. }
                    | Part::CurrentSubstitution { .. }
                    | Part::Process { .. }
            )
        }) {
            return;
        }
        // Drop each slice normally. A nested destructor adds its own slice
        // to this queue so releasing a deep expression uses bounded stack.
        thread_local! {
            static PENDING: std::cell::RefCell<Option<Vec<std::rc::Rc<[Part]>>>> =
                const { std::cell::RefCell::new(None) };
        }
        let slice = self.0.take().unwrap();
        let first = PENDING.with_borrow_mut(|queue| match queue {
            Some(queue) => {
                queue.push(slice);
                None
            }
            None => {
                *queue = Some(Vec::new());
                Some(slice)
            }
        });
        if let Some(mut slice) = first {
            loop {
                drop(slice);
                match PENDING.with_borrow_mut(|pending| {
                    let next = pending.as_mut()?.pop();
                    if next.is_none() {
                        *pending = None;
                    }
                    next
                }) {
                    Some(next) => slice = next,
                    None => break,
                }
            }
        }
    }
}

impl WordParts {
    pub fn as_slice(&self) -> &[Part] {
        self.0.as_deref().unwrap_or(&[])
    }

    pub fn as_mut_slice(&mut self) -> &mut [Part] {
        &mut *self
    }

    pub fn push(&mut self, part: Part) {
        let mut parts = Vec::with_capacity(self.len() + 1);
        parts.extend(WordParts(self.0.take()));
        parts.push(part);
        self.0 = Some(std::rc::Rc::from(parts));
    }
}

impl From<Vec<Part>> for WordParts {
    fn from(parts: Vec<Part>) -> Self {
        if parts.is_empty() {
            Self(None)
        } else {
            Self(Some(std::rc::Rc::from(parts)))
        }
    }
}

// Generated functions often repeat the same quoted parameter hundreds of times.
// Only share its syntax. Each expansion still looks up the current value, and
// the weak entries cannot keep a removed function's data alive.
fn parsed_parts(parts: Vec<Part>) -> WordParts {
    let [Part::Parameter { name, quoted }] = parts.as_slice() else {
        return parts.into();
    };
    thread_local! {
        static PARAMETERS: std::cell::RefCell<[Option<std::rc::Weak<[Part]>>; 64]> =
            const { std::cell::RefCell::new([const { None }; 64]) };
    }
    use std::hash::BuildHasher;
    let slot =
        foldhash::fast::FixedState::default().hash_one((name.as_ref(), quoted)) as usize % 64;
    if let Some(shared) =
        PARAMETERS.with_borrow(|entries| entries[slot].as_ref().and_then(std::rc::Weak::upgrade))
        && matches!(&shared[..], [Part::Parameter { name: old, quoted: q }] if old == name && q == quoted)
    {
        return WordParts(Some(shared));
    }
    let value = WordParts::from(parts);
    if let Some(rc) = value.0.as_ref() {
        PARAMETERS.with_borrow_mut(|entries| entries[slot] = Some(std::rc::Rc::downgrade(rc)));
    }
    value
}
impl std::ops::Deref for WordParts {
    type Target = [Part];
    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}
impl std::ops::DerefMut for WordParts {
    fn deref_mut(&mut self) -> &mut Self::Target {
        let Some(rc) = self.0.as_mut() else {
            return &mut [];
        };
        std::rc::Rc::make_mut(rc)
    }
}

pub struct WordPartsIter {
    parts: WordParts,
    index: usize,
}

impl WordPartsIter {
    fn empty() -> Self {
        Self {
            parts: WordParts(None),
            index: 0,
        }
    }
}

impl Iterator for WordPartsIter {
    type Item = Part;

    fn next(&mut self) -> Option<Self::Item> {
        let rc = self.parts.0.as_mut()?;
        if self.index >= rc.len() {
            return None;
        }
        let i = self.index;
        self.index += 1;
        if let Some(slice) = std::rc::Rc::get_mut(rc) {
            Some(std::mem::replace(
                &mut slice[i],
                Part::InvalidCommandSubstitution,
            ))
        } else {
            Some(rc[i].clone())
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let rem = self.parts.len() - self.index;
        (rem, Some(rem))
    }
}

impl ExactSizeIterator for WordPartsIter {}

impl IntoIterator for WordParts {
    type Item = Part;
    type IntoIter = WordPartsIter;
    fn into_iter(self) -> Self::IntoIter {
        WordPartsIter {
            parts: self,
            index: 0,
        }
    }
}

fn indirect_target(
    mut target: String,
    env: &mut crate::expansion::Expansion<'_>,
) -> Result<String, crate::expansion::Error> {
    // Indirection supplies a stored subscript. Resolve it once before
    // evaluating the parameter operation that follows the indirection.
    if let Some((base, expr)) = crate::session::array::subscript(&target)
        && is_identifier(base)
        && !expr.is_empty()
        && !matches!(expr, "@" | "*")
    {
        if env.session.is_associative(base) {
            // Later modifiers parse source subscripts. Quote the resolved key
            // so its characters survive that stage literally.
            let key = crate::arithmetic::data_key(expr, env)?;
            target = format!("{base}[{}]", quote::single_quote(&key));
        } else if crate::Session::plain_decimal(expr).is_none() {
            let index = crate::arithmetic::stored_index(expr, env)
                .map_err(|e| e.error(expr, env.session, true))?;
            target = format!("{base}[{index}]");
        }
    } else if !(is_identifier(&target)
        || array_elements_name(&target).is_some()
        || (!target.is_empty() && target.bytes().all(|b| b.is_ascii_digit()))
        || matches!(target.as_str(), "@" | "*" | "#" | "?" | "-" | "$" | "!")
        || env.session.valid_target(&target))
    {
        return Err(crate::expansion::Error::discard(format!(
            "{target}: invalid variable name"
        )));
    }
    Ok(target)
}

impl Default for Word {
    fn default() -> Self {
        Self::Literal(String::new())
    }
}

pub(crate) const DEFAULT_IFS: &str = " \t\n";

pub(crate) fn is_ifs_whitespace(sep: &str) -> bool {
    matches!(sep, " " | "\t" | "\n" | "\r" | "\x0b" | "\x0c")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alternative {
    Default,
    Alternate,
    Assign,
    Error,
}

#[derive(Clone, Debug)]
pub struct ModifyPart {
    pub name: std::borrow::Cow<'static, str>,
    pub operation: Modification,
    pub quoted: bool,
}

#[derive(Clone, Debug)]
pub struct TrimPart {
    pub name: std::borrow::Cow<'static, str>,
    pub pattern: Word,
    pub prefix: bool,
    pub longest: bool,
    pub quoted: bool,
}

#[derive(Clone, Debug)]
pub struct AlternativePart {
    pub name: std::borrow::Cow<'static, str>,
    pub check_empty: bool,
    pub op: Alternative,
    pub supplied: bool,
    pub word: Word,
    pub quoted: bool,
}

#[derive(Clone, Debug)]
pub enum Part {
    ArrayReferenceArgument,
    BadSubstitution(String),
    InvalidCommandSubstitution,
    PrefixNames {
        prefix: String,
        at: bool,
        quoted: bool,
    },
    Brace(&'static str),
    QuotedWithAt(std::borrow::Cow<'static, str>),
    BraceParameter(std::borrow::Cow<'static, str>),
    BraceTilde(&'static str),
    Range(Box<brace::Range>),
    Text(String),
    Pattern(String),
    Nested(Word),
    Elements {
        values: Vec<String>,
        at: bool,
        quoted: bool,
    },
    ModifiedElements {
        values: Vec<String>,
        // The list came from `@`. A case subject, a conditional operand and a
        // here-document body join such a list with a space, whatever IFS is.
        at: bool,
        quoted: bool,
        separator: Option<char>,
    },
    Modify(Box<ModifyPart>),
    Trim(Box<TrimPart>),
    Arithmetic {
        expression: std::rc::Rc<crate::arithmetic::Expression>,
        quoted: bool,
    },
    Parameter {
        name: std::borrow::Cow<'static, str>,
        quoted: bool,
    },
    Tilde(String),
    Unquoted(String),
    Process {
        body: Vec<Statement>,
        input: bool,
    },
    CurrentSubstitution {
        body: crate::parser::SubstitutionBody,
        quoted: bool,
        reply: bool,
    },
    Substitution {
        body: crate::parser::SubstitutionBody,
        quoted: bool,
    },
    Alternative(Box<AlternativePart>),
}

pub(crate) fn is_name_start(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_alphabetic()
}

pub(crate) fn is_name_char(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_alphanumeric()
}

// Continuations can start with a digit, e.g. after a backslash-newline.
pub(crate) fn name_chars_len(source: &str) -> usize {
    source
        .bytes()
        .take_while(|&byte| is_name_char(byte))
        .count()
}

pub fn is_identifier(name: &str) -> bool {
    let mut chars = name.bytes();
    chars.next().is_some_and(is_name_start) && chars.all(is_name_char)
}

pub(crate) fn valid_tilde_user(user: &str) -> bool {
    user.chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '+' | '.' | '@'))
}

impl Part {
    fn snapshot_staged_join(self, env: &crate::expansion::Expansion<'_>) -> Self {
        if env.staging_ifs() {
            self.with_scalar_join(env, false)
        } else {
            self
        }
    }

    // Preserve the argument vector for a quoted @ expansion. A scalar
    // destination joins modified elements with the IFS visible at this point.
    fn with_scalar_join(self, env: &crate::expansion::Expansion<'_>, join_at: bool) -> Self {
        match self {
            Self::Elements {
                values,
                at: false,
                quoted: true,
            } => Self::Text(values.join(&env.ifs_separator())),
            Self::Elements { values, at, quoted } if !at || join_at => Self::ModifiedElements {
                values,
                at,
                quoted,
                // With an empty IFS only the star form joins without a separator.
                separator: env.ifs_separator().chars().next().or(at.then_some(' ')),
            },
            other => other,
        }
    }
}

impl Word {
    pub(crate) fn array_reference_argument(&self) -> bool {
        matches!(self, Self::Expanded(parts) if matches!(parts.last(), Some(Part::ArrayReferenceArgument)))
    }

    #[inline]
    pub fn as_literal(&self) -> Option<&str> {
        match self {
            Self::Literal(s) => Some(s),
            _ => None,
        }
    }

    // Assignment words can retain an empty literal where their name was removed.
    pub(crate) fn single_parameter(&self) -> Option<&str> {
        let Self::Expanded(parts) = self else {
            return None;
        };
        let parts = match parts.as_slice() {
            [Part::Text(prefix), rest @ ..] if prefix.is_empty() => rest,
            other => other,
        };
        let [Part::Parameter { name, .. } | Part::BraceParameter(name)] = parts else {
            return None;
        };
        Some(name)
    }

    pub(crate) fn stored_parameter<'s>(&self, session: &'s crate::Session) -> Option<&'s str> {
        let name = self.single_parameter()?;
        match name.as_bytes() {
            [digit @ b'1'..=b'9'] => session
                .positional
                .as_slice()
                .get(usize::from(digit - b'1'))
                .map(String::as_str),
            _ if is_identifier(name) => session.referenced_scalar(name),
            _ => None,
        }
    }

    pub(crate) fn stored_quoted_parameter<'s>(
        &self,
        session: &'s crate::Session,
    ) -> Option<&'s str> {
        self.quoted_parameter()
            .then(|| self.stored_parameter(session))
            .flatten()
    }

    pub(crate) fn stored_single_field_parameter<'s>(
        &self,
        session: &'s crate::Session,
    ) -> Option<&'s str> {
        // A failed probe of a quoted transformation must not read IFS.
        // An indirect IFS can itself evaluate a subscript on each lookup.
        let value = self.stored_parameter(session)?;
        if self.quoted_parameter() {
            return Some(value);
        }
        if session.is_nameref("IFS") || session.ifs().as_ref() != DEFAULT_IFS {
            return None;
        }
        if value.len() >= 256 {
            let bytes = value.as_bytes();
            return (memchr::memchr3(b' ', b'\t', b'\n', bytes).is_none()
                && memchr::memchr3(b'*', b'?', b'[', bytes).is_none()
                && memchr::memchr3(b'(', b'\\', 0, bytes).is_none())
            .then_some(value);
        }
        (!value.is_empty()
            && value
                .bytes()
                .all(|b| b > b' ' && !matches!(b, b'*' | b'?' | b'[' | b'(' | b'\\')))
        .then_some(value)
    }

    pub(crate) fn quoted_parameter(&self) -> bool {
        matches!(self, Self::Expanded(parts) if matches!(&parts[..],
            [Part::Parameter { quoted: true, .. }]
            | [Part::Text(_), Part::Parameter { quoted: true, .. }]))
    }

    fn fixed_parts(&self) -> bool {
        matches!(self, Self::Literal(_))
            || matches!(self, Self::Expanded(parts) if parts.iter().all(|p| matches!(p, Part::Text(_) | Part::Unquoted(_) | Part::Pattern(_))))
    }

    fn fixed_pattern(self, extended: bool) -> String {
        if extended {
            self.extended_pattern(&|_| None, &[])
        } else {
            self.pattern(&|_| None, &[])
        }
    }

    pub fn declaration(self) -> Self {
        match self {
            Self::Expanded(parts) => Self::Declaration(parts),
            word => word,
        }
    }

    pub(crate) fn assignment_name(&self, length: std::num::NonZeroUsize) -> Option<&str> {
        let text = match self {
            Self::Literal(s) => s,
            Self::Expanded(parts) | Self::Declaration(parts) => match parts.first()? {
                Part::Text(s) => s,
                _ => return None,
            },
        };
        (text.as_bytes().get(length.get()) == Some(&b'='))
            .then(|| text.get(..length.get()))
            .flatten()
    }

    pub(crate) fn take_assignment_name(
        &mut self,
        length: std::num::NonZeroUsize,
    ) -> Option<String> {
        if let Self::Expanded(parts) = self
            && let Some(Part::Text(prefix)) = parts.first_mut()
            && prefix.len() == length.get() + 1
            && prefix.ends_with('=')
        {
            let mut name = std::mem::take(prefix);
            name.pop();
            return Some(name);
        }
        let name = self.assignment_name(length)?.to_owned();
        self.remove_assignment_prefix(name.len() + 1)?;
        Some(name)
    }

    pub fn remove_assignment_prefix(&mut self, length: usize) -> Option<()> {
        let text = match self {
            Self::Literal(s) => s,
            Self::Expanded(parts) | Self::Declaration(parts) => match parts.first_mut()? {
                Part::Text(s) => s,
                _ => return None,
            },
        };
        if length == 0 || text.as_bytes().get(length - 1) != Some(&b'=') {
            return None;
        }
        text.drain(..length);
        Some(())
    }

    pub(crate) fn literal_element_suffix(&self, key: &str) -> Option<&str> {
        let Self::Expanded(parts) = self else {
            return None;
        };
        let parts = match &parts[..] {
            [Part::Text(empty), rest @ ..] if empty.is_empty() => rest,
            rest => rest,
        };
        match parts {
            [
                Part::Parameter { name, .. } | Part::BraceParameter(name),
                Part::Text(suffix) | Part::Pattern(suffix),
            ] if name == key => Some(suffix),
            _ => None,
        }
    }

    /// A plain scalar can keep its allocation for a self-prefixed assignment.
    /// Evaluate the suffix normally. Expressions capable of changing the old
    /// value (including indexed name references) require the original snapshot.
    pub(crate) fn take_append_suffix(&mut self, target: &str, session: &crate::Session) -> bool {
        let Self::Expanded(parts) = self else {
            return false;
        };
        let start = usize::from(matches!(parts.first(), Some(Part::Text(s)) if s.is_empty()));
        let Some((head, tail)) = parts[start..].split_first() else {
            return false;
        };
        if !matches!(head, Part::Parameter { name, .. } | Part::BraceParameter(name) if name == target)
            || !session.can_append_scalar(target)
            || !tail.iter().all(|p| match p {
                Part::Text(_) | Part::Pattern(_) => true,
                Part::Parameter { name, .. } | Part::BraceParameter(name) => {
                    is_identifier(name) && !session.is_nameref(name)
                }
                _ => false,
            })
        {
            return false;
        }
        parts[start] = Part::Text(String::new());
        true
    }

    /// Resolve in lexical order so an arithmetic assignment is visible to the
    /// following expansion and a skipped parameter alternative has no effects.
    pub fn resolve(
        &mut self,
        env: &mut crate::expansion::Expansion<'_>,
    ) -> Result<(), crate::expansion::Error> {
        self.resolve_parts(env, false, false)
    }

    pub(crate) fn resolve_parts(
        &mut self,
        env: &mut crate::expansion::Expansion<'_>,
        alternative_rhs: bool,
        joined_case_pattern: bool,
    ) -> Result<(), crate::expansion::Error> {
        let parts = match self {
            Self::Literal(_) => return Ok(()),
            Self::Expanded(parts) | Self::Declaration(parts) => parts,
        };
        if let Err(error) = crate::parser::check_expansion_stack() {
            // Lowering RLIMIT_STACK can leave the current frame in the guard
            // reserve. A flat word still permits a status or scalar diagnostic.
            // Indirection, subscripts and nested syntax need the normal budget.
            let flat = parts.iter().all(|part| match part {
                Part::Text(_) | Part::Pattern(_) | Part::Unquoted(_) => true,
                Part::Parameter { name, .. } | Part::BraceParameter(name) => {
                    matches!(name.as_ref(), "?" | "$" | "#")
                        || is_identifier(name)
                            && !env.session.is_nameref(name)
                            && env.session.stored_scalar(name).is_some()
                }
                _ => false,
            });
            if !flat {
                return Err(crate::expansion::Error::discard(error.message()));
            }
        }
        let literal = modifier::scalar_part;
        let count = parts.len();
        let mixed = count > 1;
        for (index, part) in parts.iter_mut().enumerate() {
            // Bash names `!reference` in the diagnostics of `?` and `=`.
            let mut indirect_shown = None;
            if let Part::PrefixNames { prefix, at, quoted } = part {
                *part = Part::Elements {
                    values: env.variable_names(prefix),
                    at: *at,
                    quoted: *quoted,
                }
                .snapshot_staged_join(env);
                continue;
            }
            if matches!(part, Part::InvalidCommandSubstitution) {
                return Err(crate::expansion::Error::discard_line(
                    "unterminated command substitution",
                ));
            }
            if let Part::BadSubstitution(text) = part {
                let message = format!("{text}: bad substitution");
                return Err(if env.session.exit_on_error() && !env.session.interactive {
                    crate::expansion::Error::fatal(message, 1)
                } else {
                    crate::expansion::Error::discard(message)
                });
            }
            let with_at = matches!(part, Part::QuotedWithAt(_));
            if let Part::QuotedWithAt(name) = part {
                *part = Part::Parameter {
                    name: std::mem::take(name),
                    quoted: true,
                };
            }
            if let Part::BraceParameter(name) = part {
                *part = Part::Parameter {
                    name: std::mem::take(name),
                    quoted: false,
                };
            }
            if let Part::Parameter { name, quoted } = part
                && let Some(reference) = name.strip_prefix('!')
                && env.session.is_nameref(reference)
            {
                let target = env.session.read_reference_name(reference);
                if matches!(target, Some(std::borrow::Cow::Borrowed(_))) {
                    return Err(crate::expansion::Error::discard(format!(
                        "{reference}: invalid indirect expansion"
                    )));
                }
                *part = literal(target.unwrap_or_default().into_owned(), *quoted);
                continue;
            }
            if let Part::Parameter { name, quoted } = part
                && env.session.is_nameref(name)
            {
                let Some(target) = env.session.read_reference_name(name) else {
                    if env.session.nounset {
                        return Err(env.missing(name, "unbound variable"));
                    }
                    *part = literal(String::new(), *quoted);
                    continue;
                };
                if array_elements_name(&target).is_some() {
                    *name = target.into_owned().into();
                }
            }
            let alternative = matches!(part, Part::Alternative(_));
            let plain_quote = match part {
                Part::Parameter { quoted, .. } => Some(*quoted),
                _ => None,
            };
            let name = match part {
                Part::Parameter { name, .. } => Some(name),
                Part::Alternative(alt) => Some(&mut alt.name),
                Part::Trim(trim) => Some(&mut trim.name),
                Part::Modify(modify) => Some(&mut modify.name),
                _ => None,
            };
            if let Some(name) = name {
                // A prefix assignment to a nameref's target shadows the full
                // stored array. Read the temporary scalar as an array of one.
                if env.has_pending_assignments()
                    && let Some((base, _, _)) =
                        array_elements_name(name.strip_prefix('#').unwrap_or(name))
                    && env.session.is_nameref(base)
                    && let Ok(std::borrow::Cow::Owned(target)) = env.session.reference_name(base)
                    && env.temporary_scalar(&target).is_some()
                {
                    let start = name.len() - name.trim_start_matches(['#', '!']).len();
                    let end = start + base.len();
                    name.to_mut().replace_range(start..end, &target);
                }
                if name.ends_with("[]") {
                    return Err(crate::expansion::Error::discard(format!(
                        "{name}: bad array subscript"
                    )));
                }
                if let Some(reference) = name.strip_prefix('!')
                    && (!env.session.nounset || plain_quote.is_none())
                    && (matches!(reference, "@" | "*")
                        && env.session.positional.as_slice().is_empty()
                        || reference.as_bytes().first().is_some_and(u8::is_ascii_digit)
                            && reference
                                .parse::<usize>()
                                .ok()
                                .is_none_or(|i| i > env.session.positional.len()))
                {
                    indirect_shown = Some(std::mem::take(name));
                }
                if let Some(reference) = name.strip_prefix('!').filter(|s| {
                    !s.is_empty()
                        && !env.session.is_nameref(s)
                        && (plain_quote.is_none() || array_elements_name(name).is_none())
                }) {
                    // An empty list has no target. A single empty element is
                    // still an invalid variable name.
                    let mut value = modifier::value(reference, env)?;
                    if value.as_deref() == Some("")
                        && let Some((base, "@" | "*")) = crate::session::array::subscript(reference)
                        && env
                            .session
                            .referenced_array_len(base)
                            .map_or_else(|| !env.session.has_assigned_value(base), |len| len == 0)
                    {
                        value = None;
                    }
                    match value {
                        None if plain_quote.is_some()
                            && !env.session.nounset
                            && env.session.stored_array_len(reference).is_some() =>
                        {
                            *part = literal(String::new(), plain_quote.unwrap());
                            continue;
                        }
                        // A declared variable without a value, or an unset element
                        // of one, has no value. The operator applies to that, as in Bash.
                        None if env.session.declared(
                            crate::session::array::subscript(reference)
                                .map_or(reference, |(base, _)| base),
                        ) =>
                        {
                            if env.session.nounset && !alternative {
                                return Err(env.missing(name, "unbound variable"));
                            }
                            indirect_shown = Some(std::mem::take(name));
                        }
                        None => {
                            let message = format!("{reference}: invalid indirect expansion");
                            return Err(if env.session.nounset {
                                crate::expansion::Error::fatal(message, 1)
                            } else {
                                crate::expansion::Error::discard(message)
                            });
                        }
                        Some(target) => {
                            let target = indirect_target(target, env)?.into();
                            indirect_shown = Some(std::mem::replace(name, target));
                        }
                    }
                }
            }
            if joined_case_pattern
                && let Part::Parameter { name, quoted: true } = part
                && (name == "@" || array_elements_name(name).is_some_and(|(_, at, _)| at))
            {
                let modifier::Values::Elements(values, _) = modifier::Values::read(name, env)?
                else {
                    unreachable!()
                };
                *part = joined_case_list(&values, env);
                continue;
            }
            if alternative_rhs
                && let Part::Parameter {
                    name,
                    quoted: false,
                } = part
            {
                if name == "*" && env.session.ifs().is_empty() {
                    let args = env.session.positional.as_slice();
                    *part = Part::Elements {
                        values: args
                            .iter()
                            .enumerate()
                            .filter(|(i, arg)| {
                                !arg.is_empty()
                                    || *i == 0 && index > 0
                                    || *i + 1 == args.len() && index + 1 < count
                            })
                            .map(|(_, arg)| arg.clone())
                            .collect(),
                        at: false,
                        quoted: false,
                    };
                    continue;
                }
                if array_elements_name(name).is_some_and(|(_, at, _)| at) {
                    let ifs = env.session.ifs();
                    if !ifs.is_empty() && !ifs.starts_with(' ') {
                        let split_on_space = ifs.contains(' ');
                        let modifier::Values::Elements(values, _) =
                            modifier::Values::read(name, env)?
                        else {
                            unreachable!()
                        };
                        // A whole Bash array on a selected operand expands
                        // before outer splitting. Positional $@ below keeps
                        // one initial field per argument.
                        *part = if values.is_empty() || split_on_space {
                            Part::Elements {
                                values,
                                at: true,
                                quoted: true,
                            }
                        } else {
                            Part::Text(values.join(" "))
                        };
                        continue;
                    }
                }
            }
            // Later parts can run a current-shell substitution that changes
            // the positional arguments. Preserve the list visible here.
            if (mixed || alternative_rhs)
                && let Part::Parameter { name, quoted } = part
                && (name == "@" || name == "*" && !*quoted)
            {
                *part = Part::Elements {
                    values: env.session.positional.as_slice().to_vec(),
                    at: name == "@",
                    quoted: *quoted,
                }
                .snapshot_staged_join(env);
                continue;
            }
            if let Part::Parameter { name, quoted } = part
                && let Some((base, at, keys)) = array_elements_name(name)
                && !env.shadows(base)
            {
                if *quoted
                    && !at
                    && !keys
                    && let Some(joined) = env.session.join_array(base, || env.ifs_separator())
                {
                    *part = Part::Text(joined);
                    continue;
                }
                if (mixed || !*quoted)
                    && let Some(value) = snapshot_array(base, at, keys, *quoted, env)
                {
                    *part = value.snapshot_staged_join(env);
                    continue;
                }
            }
            let mut element_subject = None;
            let uses_subject = match &*part {
                Part::Trim(_) => true,
                Part::Modify(m) => matches!(
                    m.operation,
                    Modification::Case { .. }
                        | Modification::Replace { .. }
                        | Modification::Slice { .. }
                ),
                _ => false,
            };
            let slice = matches!(part, Part::Modify(m) if matches!(m.operation, Modification::Slice { .. }));
            let subject_info = match &*part {
                Part::Trim(t) => Some((t.name.as_ref(), t.quoted)),
                Part::Modify(m) => Some((m.name.as_ref(), m.quoted)),
                _ => None,
            };
            if let Some((name, quoted)) = subject_info
                && (!env.session.nounset || slice)
                && !env.session.is_nameref(name)
            {
                // Parameter operators on an absent subject do not expand their
                // pattern or arithmetic bounds. Keep empty array field cardinality.
                if uses_subject
                    && let Some((base, at, false)) = array_elements_name(name)
                    && !env.shadows(base)
                    && env.session.referenced_array_len(base).map_or_else(
                        || {
                            env.lookup(base).is_none()
                                && env
                                    .lookup(&array_indexes_key(base))
                                    .is_none_or(|indexes| indexes.is_empty())
                        },
                        |len| len == 0,
                    )
                {
                    *part = Part::Elements {
                        values: Vec::new(),
                        at,
                        quoted,
                    };
                    continue;
                }
                if uses_subject
                    && absent_position(name, env.session).unwrap_or_else(|| {
                        array_elements_name(name).is_none()
                            && (crate::session::array::subscript(name).is_some()
                                || is_identifier(name) && env.borrowed_scalar(name).is_none())
                    })
                {
                    // A dynamic parameter such as RANDOM changes on each read.
                    // Its presence and the operand value must come from the same lookup.
                    let Some(text) = modifier::value(name, env)? else {
                        if env.session.nounset {
                            return Err(env.missing(name, "unbound variable"));
                        }
                        *part = literal(String::new(), quoted);
                        continue;
                    };
                    element_subject = Some(text);
                }
            }
            match part {
                Part::Tilde(s) => *part = Part::Text(tilde(s, env)),
                Part::Modify(m) => {
                    let join_at = m.quoted || matches!(m.operation, Modification::Quote);
                    *part = m
                        .operation
                        .evaluate(&m.name, m.quoted, env, element_subject)?
                        .with_scalar_join(env, join_at);
                }
                Part::Trim(t) => {
                    if t.pattern.fixed_parts()
                        && let Some(text) = env.borrowed_scalar(&t.name)
                    {
                        let extended = env.session.shopt.glob.extglob;
                        let source = std::mem::take(&mut t.pattern).fixed_pattern(extended);
                        let _locale = crate::pattern::parameter_locale(env.session, &source);
                        let compiled =
                            crate::pattern::ParameterPattern::new(&source, extended, None);
                        let cut =
                            crate::pattern::trim_boundary(text, &compiled, t.prefix, t.longest);
                        let result = match cut {
                            Some(index) if t.prefix => &text[index..],
                            Some(index) => &text[..index],
                            None => text,
                        };
                        *part = literal(result.to_owned(), t.quoted);
                        continue;
                    }
                    let values = match element_subject {
                        Some(text) => modifier::Values::Scalar(text),
                        None => modifier::Values::read(&t.name, env)?,
                    };
                    let pattern = env.pattern(std::mem::take(&mut t.pattern))?;
                    let _locale = crate::pattern::parameter_locale(env.session, &pattern);
                    let compiled = crate::pattern::ParameterPattern::new(
                        &pattern,
                        env.session.shopt.glob.extglob,
                        None,
                    );
                    *part = values
                        .map(t.quoted, |v| {
                            crate::pattern::trim(v, &compiled, t.prefix, t.longest)
                        })
                        .with_scalar_join(env, true);
                }
                Part::Arithmetic { expression, quoted } => {
                    let value = expression.expand(env)?;
                    *part = literal(value.to_string(), *quoted);
                }
                Part::Process { body, input } => {
                    *part = Part::Text(env.process(std::mem::take(body), *input)?);
                }
                Part::CurrentSubstitution {
                    body,
                    quoted,
                    reply,
                } => {
                    *part = literal(
                        env.current_capture(&body.resolve(env.session)?, *reply)?,
                        *quoted,
                    );
                }
                Part::Substitution { body, quoted } => {
                    *part = literal(env.capture_substitution(body)?, *quoted);
                }
                Part::Alternative(alt) => {
                    let AlternativePart {
                        name,
                        check_empty,
                        op,
                        supplied,
                        word,
                        quoted,
                    } = alt.as_mut();
                    let element = if *op == Alternative::Assign {
                        env.assignment_element(name)?
                    } else {
                        None
                    };
                    if *op == Alternative::Alternate
                        && let Some(value) = env.borrowed_scalar(name)
                    {
                        if !*check_empty || !value.is_empty() {
                            *part = resolved_operand(word, *quoted, env, joined_case_pattern)?;
                        } else {
                            *part = literal(String::new(), *quoted);
                        }
                        continue;
                    }
                    let elements = array_elements_name(name);
                    // A successful + alternative never reads the elements.
                    // Multiple quoted @ fields stay distinct even if all are empty.
                    if *op == Alternative::Alternate
                        && let Some((base, at, false)) = elements
                        && !env.shadows(base)
                        && let Some(len) = env.session.stored_array_len(base)
                        && len > 0
                        && (!*check_empty || len > 1 && (at || !*quoted))
                    {
                        *part = resolved_operand(word, *quoted, env, joined_case_pattern)?;
                        continue;
                    }
                    let (set, original) =
                        if matches!(name.as_ref(), "@" | "*") || elements.is_some() {
                            let modifier::Values::Elements(values, at) =
                                modifier::Values::read(name, env)?
                            else {
                                unreachable!()
                            };
                            let separator = env.ifs_separator();
                            let nonempty = values.iter().any(|s| !s.is_empty())
                                || values.len() > 1 && (at || !*quoted || !separator.is_empty());
                            let set = !values.is_empty() && (!*check_empty || nonempty);
                            let part = if !at && !*quoted && !separator.is_empty() {
                                Part::Unquoted(values.join(&separator))
                            } else {
                                Part::Elements {
                                    values,
                                    at,
                                    quoted: *quoted,
                                }
                            };
                            (set, part.snapshot_staged_join(env))
                        } else {
                            let value = if let Some(element) = &element {
                                element.value(env.session)
                            } else {
                                modifier::value(name, env)?
                            };
                            let set = value
                                .as_ref()
                                .is_some_and(|s| !*check_empty || !s.is_empty());
                            (set, literal(value.unwrap_or_default(), *quoted))
                        };
                    let use_word_if_set = *op == Alternative::Alternate;
                    if set == use_word_if_set {
                        if matches!(*op, Alternative::Assign | Alternative::Error) {
                            let shown = indirect_shown.as_deref();
                            word.resolve(env)?;
                            let operand = std::mem::take(word);
                            let value = operand
                                .scalar(&|k| env.lookup(k), env.session.positional.as_slice());
                            if *op == Alternative::Error {
                                let default = if *check_empty {
                                    "parameter null or not set"
                                } else {
                                    "parameter not set"
                                };
                                return Err(env.missing(
                                    shown.unwrap_or(name),
                                    if *supplied { &value } else { default },
                                ));
                            }
                            // An unset indirect element cannot be assigned.
                            if *op == Alternative::Assign
                                && name.is_empty()
                                && let Some(shown) = shown
                            {
                                return Err(crate::expansion::Error::discard(format!(
                                    "{shown}: invalid indirect expansion"
                                )));
                            }
                            let value = env.assign_parameter(name, element, value)?;
                            *part = literal(value, *quoted);
                            continue;
                        }
                        *part = resolved_operand(word, *quoted, env, joined_case_pattern)?;
                    } else {
                        *part = if use_word_if_set {
                            match original {
                                Part::Elements {
                                    ref values,
                                    at: true,
                                    ..
                                } if values.is_empty() => original,
                                _ => literal(String::new(), *quoted),
                            }
                        } else {
                            original
                        };
                    }
                    if joined_case_pattern
                        && let Part::Elements {
                            values,
                            at: true,
                            quoted: true,
                        } = part
                    {
                        *part = joined_case_list(values, env);
                    }
                }
                Part::Parameter {
                    name,
                    quoted: false,
                } if name == "*" && env.staging_ifs() => {
                    *part = Part::ModifiedElements {
                        values: env.session.positional.as_slice().to_vec(),
                        at: false,
                        separator: env.ifs_separator().chars().next(),
                        quoted: false,
                    };
                }
                Part::Parameter { name, quoted: true } if name == "*" => {
                    // A later expansion in this word can change IFS or the arguments.
                    *part =
                        Part::Text(env.session.positional.as_slice().join(&env.ifs_separator()));
                }
                Part::Parameter { name, quoted: true }
                    if name.ends_with("[*]") && array_elements_name(name).is_some() =>
                {
                    let separator = env.ifs_separator().into_owned();
                    let modifier::Values::Elements(values, _) = modifier::Values::read(name, env)?
                    else {
                        unreachable!()
                    };
                    *part = Part::Text(values.join(&separator));
                }
                Part::Parameter { name, quoted }
                    if !matches!(name.as_ref(), "@" | "*")
                        && array_elements_name(name).is_none() =>
                {
                    let value = modifier::value(name, env)?;
                    // Only an unset scalar can disappear with an empty "$@".
                    // A bound empty value is an explicitly quoted argument.
                    if with_at && value.is_none() && !env.session.nounset {
                        *part = Part::Unquoted(String::new());
                        continue;
                    }
                    if env.session.nounset && value.is_none() {
                        return Err(env.missing(
                            indirect_shown
                                .as_deref()
                                .unwrap_or_else(|| name.strip_prefix('#').unwrap_or(name)),
                            "unbound variable",
                        ));
                    }
                    *part = literal(
                        value.unwrap_or_else(|| {
                            if name.starts_with('#') {
                                "0".into()
                            } else {
                                String::new()
                            }
                        }),
                        *quoted,
                    );
                }
                _ => {}
            }
        }
        if let [Part::Text(value)] = parts.as_mut_slice() {
            // A resolved quoted scalar already owns the complete field.
            *self = Self::Literal(std::mem::take(value));
        }
        Ok(())
    }

    /// Join every resolved `@` list with a space instead of the IFS in effect,
    /// including lists inside a selected operand such as `${x:-${@:1}}`.
    pub(crate) fn join_lists_with_space(&mut self) {
        if let Self::Expanded(parts) | Self::Declaration(parts) = self {
            for part in parts.as_mut_slice() {
                match part {
                    Part::ModifiedElements {
                        at: true,
                        separator,
                        ..
                    } => *separator = Some(' '),
                    Part::Nested(word) => word.join_lists_with_space(),
                    _ => {}
                }
            }
        }
    }

    pub fn scalar(
        mut self,
        lookup: &dyn Fn(&str) -> Option<String>,
        positional: &[String],
    ) -> String {
        if let Self::Literal(s) = self {
            return s;
        }
        if let Self::Expanded(parts) | Self::Declaration(parts) = &mut self
            && let [Part::Unquoted(value) | Part::Text(value)] = parts.as_mut_slice()
        {
            return std::mem::take(value);
        }
        let mut text = String::new();
        self.expand_into(&mut Output::Scalar(&mut text), lookup, positional, "");
        text
    }

    #[cfg(test)]
    pub fn fields(
        self,
        lookup: &dyn Fn(&str) -> Option<String>,
        positional: &[String],
    ) -> Vec<String> {
        let mut words = Vec::new();
        self.append_fields(
            lookup,
            positional,
            || lookup("IFS").map(Into::into),
            Some(&Default::default()),
            &mut words,
        )
        .unwrap();
        words
    }

    pub fn append_fields<'s>(
        mut self,
        lookup: &dyn Fn(&str) -> Option<String>,
        positional: &[String],
        get_ifs: impl FnOnce() -> Option<std::borrow::Cow<'s, str>>,
        globbing: Option<&crate::pattern::GlobOptions>,
        words: &mut Vec<String>,
    ) -> Result<(), crate::expansion::Error> {
        if let Self::Literal(s) = self {
            words.push(s);
            return Ok(());
        }
        // Quoted text forms one field even when empty. Reuse the first
        // string and avoid reading an implicit IFS with dynamic side effects.
        if let Self::Expanded(parts) | Self::Declaration(parts) = &mut self
            && let [Part::Text(first), rest @ ..] = parts.as_mut_slice()
            && rest.iter().all(|part| matches!(part, Part::Text(_)))
        {
            let mut text = std::mem::take(first);
            for part in rest {
                if let Part::Text(fragment) = part {
                    text.push_str(fragment);
                }
            }
            words.push(text);
            return Ok(());
        }
        if let Self::Expanded(parts) = &self
            && matches!(parts.as_slice(), [Part::Parameter { name, quoted: true }] if name == "@")
        {
            words.extend_from_slice(positional);
            return Ok(());
        }
        let ifs = get_ifs();
        // A standalone, already-resolved expansion can write complete fields
        // directly when no field can be a pathname pattern. Keep small words
        // on the ordinary path and recognize only Bash's three IFS spaces.
        if let Self::Expanded(parts) = &self
            && let [Part::Unquoted(text)] = parts.as_slice()
            && text.len() >= 256
            && ifs
                .as_deref()
                .is_none_or(|ifs| ifs == crate::word::DEFAULT_IFS)
            && globbing.is_none_or(|glob| {
                memchr::memchr3(b'*', b'?', b'[', text.as_bytes()).is_none()
                    && !(glob.extglob && text.contains('('))
            })
        {
            words.extend(default_fields(text).map(str::to_owned));
            return Ok(());
        }
        let mut fields = Fields {
            lookup,
            globbing,
            words,
            current: Field::default(),
            error: None,
            present: false,
            whitespace: false,
        };
        self.expand_into(
            &mut Output::Fields(&mut fields),
            lookup,
            positional,
            ifs.as_deref().unwrap_or(crate::word::DEFAULT_IFS),
        );
        fields.finish_field();
        fields.error.map_or(Ok(()), Err)
    }

    pub fn pattern(self, lookup: &dyn Fn(&str) -> Option<String>, positional: &[String]) -> String {
        self.expand_pattern(PatternKind::Glob, lookup, positional)
    }

    pub(crate) fn case_pattern(
        self,
        lookup: &dyn Fn(&str) -> Option<String>,
        positional: &[String],
        extended: bool,
        first_field: bool,
    ) -> String {
        self.expand_pattern(
            PatternKind::Case {
                extended,
                first_field,
            },
            lookup,
            positional,
        )
    }

    pub fn extended_pattern(
        self,
        lookup: &dyn Fn(&str) -> Option<String>,
        positional: &[String],
    ) -> String {
        self.expand_pattern(PatternKind::Extended, lookup, positional)
    }

    pub(crate) fn replacement(
        self,
        lookup: &dyn Fn(&str) -> Option<String>,
        positional: &[String],
    ) -> String {
        self.expand_pattern(PatternKind::Replacement, lookup, positional)
    }
    pub fn regex(self, lookup: &dyn Fn(&str) -> Option<String>, positional: &[String]) -> String {
        self.expand_pattern(PatternKind::Regex { scan_from: 0 }, lookup, positional)
    }

    fn expand_pattern(
        self,
        kind: PatternKind,
        lookup: &dyn Fn(&str) -> Option<String>,
        positional: &[String],
    ) -> String {
        // All pattern renderers copy an unquoted fragment verbatim. Borrow it
        // from the stored word instead of cloning and consuming its part list.
        if let Self::Expanded(parts) | Self::Declaration(parts) = &self
            && let [Part::Unquoted(text) | Part::Pattern(text)] = parts.as_slice()
        {
            return text.clone();
        }
        let mut text = String::new();
        self.expand_into(
            &mut Output::Pattern(&mut text, kind),
            lookup,
            positional,
            "",
        );
        text
    }

    fn expand_into(
        self,
        output: &mut Output,
        lookup: &dyn Fn(&str) -> Option<String>,
        positional: &[String],
        ifs: &str,
    ) {
        let parts = |word: Word, output: &mut Output| match word {
            Self::Literal(s) => {
                output.append(&s, true, ifs);
                WordPartsIter::empty()
            }
            Self::Declaration(_) if matches!(output, Output::Fields(_)) => {
                output.append(&word.scalar(lookup, positional), true, ifs);
                WordPartsIter::empty()
            }
            Self::Expanded(p) | Self::Declaration(p) => p.into_iter(),
        };
        let mut cursor = parts(self, output);
        let mut parents = Vec::new();
        loop {
            let Some(part) = cursor.next() else {
                let Some(parent) = parents.pop() else { break };
                cursor = parent;
                continue;
            };
            let part = match part {
                Part::BraceParameter(name) => Part::Parameter {
                    name,
                    quoted: false,
                },
                other => other,
            };
            match part {
                Part::ArrayReferenceArgument => {}
                Part::QuotedWithAt(_) | Part::BraceParameter(_) => unreachable!(),
                Part::Modify(_) => {
                    unreachable!("parameter modifiers resolve before field splitting")
                }
                Part::ModifiedElements {
                    values,
                    quoted,
                    separator,
                    ..
                } => {
                    if matches!(output, Output::Fields(_))
                        || quoted
                            && matches!(
                                output,
                                Output::Pattern(
                                    _,
                                    PatternKind::Case {
                                        first_field: true,
                                        ..
                                    }
                                )
                            )
                    {
                        if output.elements(&values, quoted, ifs) {
                            return;
                        }
                    } else {
                        let mut buf = [0; 4];
                        let joined_case = quoted
                            && matches!(
                                output,
                                Output::Pattern(
                                    _,
                                    PatternKind::Case {
                                        first_field: false,
                                        ..
                                    }
                                )
                            );
                        let sep = separator.map_or(if joined_case { " " } else { "" }, |c| {
                            c.encode_utf8(&mut buf)
                        });
                        for (i, value) in values.iter().enumerate() {
                            if i > 0 {
                                output.append(sep, quoted, ifs);
                            }
                            output.append(value, quoted, ifs);
                        }
                    }
                }
                Part::Elements { values, at, quoted } => {
                    if at || !quoted && matches!(output, Output::Fields(_)) {
                        if output.elements(&values, quoted, ifs) {
                            return;
                        }
                    } else {
                        output.append(&values.join(&ifs_separator(lookup)), quoted, ifs);
                    }
                }
                Part::PrefixNames { .. }
                | Part::InvalidCommandSubstitution
                | Part::BadSubstitution(_)
                | Part::CurrentSubstitution { .. }
                | Part::Substitution { .. }
                | Part::Process { .. }
                | Part::Arithmetic { .. }
                | Part::Trim(_)
                | Part::Tilde(_) => {
                    unreachable!(
                        "command and arithmetic substitutions are resolved before field splitting"
                    )
                }
                Part::Brace(text) | Part::BraceTilde(text) => output.append(text, true, ifs),
                Part::Range(range) => output.append(&range.spelling, true, ifs),
                Part::Text(s) => output.append(&s, true, ifs),
                Part::Pattern(s) => match output {
                    Output::Scalar(text) | Output::Pattern(text, _) => text.push_str(&s),
                    Output::Fields(fields) => fields.literal(&s, true),
                },
                Part::Nested(word) => {
                    if cursor.len() != 0 {
                        parents.push(cursor);
                    }
                    cursor = parts(word, output);
                }
                Part::Unquoted(s) => output.append(&s, false, ifs),
                Part::Parameter { name, quoted }
                    if name == "@"
                        || (name == "*" && !quoted && matches!(output, Output::Fields(_))) =>
                {
                    if output.elements(positional, quoted, ifs) {
                        return;
                    }
                }
                Part::Parameter { name, quoted } if array_elements_name(&name).is_some() => {
                    let (base, at, keys) = array_elements_name(&name).unwrap();
                    let values = array_elements(base, keys, lookup).unwrap_or_default();
                    if at || (!quoted && matches!(output, Output::Fields(_))) {
                        if output.elements(&values, quoted, ifs) {
                            return;
                        }
                    } else {
                        output.append(&values.join(&ifs_separator(lookup)), quoted, ifs);
                    }
                }
                Part::Parameter { name, quoted } => {
                    let value = parameter(&name, lookup, positional).unwrap_or_else(|| {
                        if name.starts_with('#') {
                            "0".into()
                        } else {
                            String::new()
                        }
                    });
                    output.append(&value, quoted, ifs);
                }
                Part::Alternative(alt) => {
                    let AlternativePart {
                        name,
                        check_empty,
                        op,
                        supplied: _,
                        word,
                        quoted,
                    } = *alt;
                    let value = parameter(&name, lookup, positional);
                    let set = value
                        .as_ref()
                        .is_some_and(|s| !check_empty || !s.is_empty());
                    let use_word_if_set = op == Alternative::Alternate;
                    if set == use_word_if_set {
                        if cursor.len() != 0 {
                            parents.push(cursor);
                        }
                        cursor = parts(word, output);
                    } else {
                        let original = if use_word_if_set { None } else { value };
                        output.append(original.as_deref().unwrap_or(""), quoted, ifs);
                    }
                }
            }
        }
    }
}

enum PatternKind {
    Case { extended: bool, first_field: bool },
    Replacement,
    Glob,
    Extended,
    Regex { scan_from: usize },
}

enum Output<'out, 'fields> {
    Scalar(&'out mut String),
    Pattern(&'out mut String, PatternKind),
    Fields(&'out mut Fields<'fields>),
}

impl Output<'_, '_> {
    // A case arm matches only the first expanded field. All parts were
    // resolved before rendering, including side effects in later fields.
    fn elements(&mut self, values: &[String], quoted: bool, ifs: &str) -> bool {
        if quoted
            && values.len() > 1
            && matches!(
                self,
                Self::Pattern(
                    _,
                    PatternKind::Case {
                        first_field: true,
                        ..
                    }
                )
            )
        {
            self.append(&values[0], true, ifs);
            return true;
        }
        for (i, value) in values.iter().enumerate() {
            if i != 0 {
                match self {
                    Self::Scalar(text) | Self::Pattern(text, _) => text.push(' '),
                    Self::Fields(fields)
                        if !quoted
                            && ifs.as_bytes().first().is_some_and(|b| {
                                !matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 11 | 12)
                            }) =>
                    {
                        // An implicit non-whitespace IFS separator emits even an
                        // empty field. The final field still needs actual text.
                        fields.emit();
                        fields.present = false;
                        fields.whitespace = false;
                    }
                    Self::Fields(fields) if !quoted && !ifs.is_empty() => fields.whitespace = true,
                    Self::Fields(fields) => fields.finish_field(),
                }
            }
            self.append(value, quoted, ifs);
        }
        false
    }

    fn append(&mut self, text: &str, quoted: bool, ifs: &str) {
        match self {
            Self::Scalar(buffer) => buffer.push_str(text),
            Self::Pattern(buffer, PatternKind::Replacement) => {
                if !quoted || !text.contains(['\\', '&']) {
                    buffer.push_str(text);
                    return;
                }
                for c in text.chars() {
                    if quoted && matches!(c, '\\' | '&') {
                        buffer.push('\\');
                    }
                    buffer.push(c);
                }
            }
            Self::Pattern(buffer, _) if !quoted => buffer.push_str(text),
            Self::Pattern(
                buffer,
                PatternKind::Extended | PatternKind::Case { extended: true, .. },
            ) => crate::pattern::quote_pattern(buffer, text, true),
            Self::Pattern(
                buffer,
                PatternKind::Glob
                | PatternKind::Case {
                    extended: false, ..
                },
            ) => quote_into(buffer, text),
            Self::Pattern(buffer, PatternKind::Regex { scan_from }) => {
                crate::test_expression::quote_regex(buffer, scan_from, text)
            }
            Self::Fields(fields) => fields.expansion(text, quoted, ifs),
        }
    }
}

// Whether a positional parameter is absent. $0 always has a value. None if the
// name is not a position.
fn absent_position(name: &str, session: &crate::Session) -> Option<bool> {
    match name.as_bytes() {
        [digit @ b'1'..=b'9'] => {
            Some(session.positional.as_slice().len() < usize::from(digit - b'0'))
        }
        [b'0'..=b'9', ..] => {
            Some(name.bytes().any(|b| b != b'0') && session.positional_value(name).is_none())
        }
        _ => None,
    }
}

// The internal index query cannot collide with a Bash identifier. Sparse arrays
// enumerate their occupied indexes in ascending order, including empty values.
pub(crate) fn array_elements_name(name: &str) -> Option<(&str, bool, bool)> {
    let (name, keys) = name.strip_prefix('!').map_or((name, false), |s| (s, true));
    let base = name
        .strip_suffix("[@]")
        .or_else(|| name.strip_suffix("[*]"))?;
    is_identifier(base).then_some((base, name.ends_with("[@]"), keys))
}

fn array_elements(
    base: &str,
    keys: bool,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Option<Vec<String>> {
    let indexes = lookup(&array_indexes_key(base))?;
    Some(
        indexes
            .split('\0')
            .filter(|i| !i.is_empty())
            .filter_map(|i| {
                if keys {
                    Some(i.to_owned())
                } else {
                    lookup(&format!("{base}[{i}]"))
                }
            })
            .collect(),
    )
}

fn parameter(
    name: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
    positional: &[String],
) -> Option<String> {
    if name == "*" || name == "@" {
        return (!positional.is_empty()).then(|| positional.join(&ifs_separator(lookup)));
    }
    if name == "#" {
        return Some(positional.len().to_string());
    }
    if let Some(name) = name.strip_prefix('#') {
        let count = if matches!(name, "@" | "*") {
            positional.len()
        } else if let Some((base, _, _)) = array_elements_name(name) {
            lookup(&array_indexes_key(base))?
                .split('\0')
                .filter(|i| !i.is_empty())
                .count()
        } else {
            character_count(&parameter(name, lookup, positional)?)
        };
        return Some(count.to_string());
    }
    if let Some((base, _, keys)) = array_elements_name(name) {
        return array_elements(base, keys, lookup)
            .map(|values| values.join(&ifs_separator(lookup)));
    }
    if name.starts_with(|c: char| c.is_ascii_digit()) && name != "0" {
        return positional
            .get(name.parse::<usize>().ok()?.checked_sub(1)?)
            .cloned();
    }
    lookup(name)
}

fn snapshot_array(
    base: &str,
    at: bool,
    keys: bool,
    quoted: bool,
    env: &crate::expansion::Expansion<'_>,
) -> Option<Part> {
    let mut values = Vec::new();
    env.session
        .append_array_fields(base, keys, &mut values)
        .then(|| {
            if !at && quoted {
                // The separator belongs to this expansion, even if a later
                // parameter assignment in the same word changes IFS.
                Part::Text(values.join(&env.ifs_separator()))
            } else {
                Part::Elements { values, at, quoted }
            }
        })
}

fn ifs_separator(lookup: &dyn Fn(&str) -> Option<String>) -> std::borrow::Cow<'static, str> {
    let Some(mut ifs) = lookup("IFS") else {
        return " ".into();
    };
    ifs.truncate(ifs.chars().next().map_or(0, char::len_utf8));
    ifs.into()
}

pub(crate) fn default_fields(text: &str) -> impl Iterator<Item = &str> {
    let mut start = 0;
    memchr::memchr3_iter(b' ', b'\t', b'\n', text.as_bytes())
        .chain(std::iter::once(text.len()))
        .filter_map(move |end| {
            let field = &text[start..end];
            start = end + 1;
            (!field.is_empty()).then_some(field)
        })
}

// Visit separator spans until the callback returns false. A single delimiter can
// use str's character search even when the delimiter is a multibyte scalar.
pub(crate) fn separators(text: &str, ifs: &str, mut visit: impl FnMut(usize, &str) -> bool) {
    let mut chars = ifs.chars();
    let Some(first) = chars.next() else { return };
    if chars.next().is_none() {
        for (i, sep) in text.match_indices(first) {
            if !visit(i, sep) {
                break;
            }
        }
    } else if ifs == crate::word::DEFAULT_IFS {
        for i in memchr::memchr3_iter(b' ', b'\t', b'\n', text.as_bytes()) {
            if !visit(i, &text[i..i + 1]) {
                break;
            }
        }
    } else if let [a, b] = ifs.as_bytes()
        && ifs.is_ascii()
    {
        for i in memchr::memchr2_iter(*a, *b, text.as_bytes()) {
            if !visit(i, &text[i..i + 1]) {
                break;
            }
        }
    } else if let [a, b, c] = ifs.as_bytes()
        && ifs.is_ascii()
    {
        for i in memchr::memchr3_iter(*a, *b, *c, text.as_bytes()) {
            if !visit(i, &text[i..i + 1]) {
                break;
            }
        }
    } else if ifs.len() > 64 && !ifs.is_ascii() {
        long_separators(text, ifs, visit);
    } else if text.len() < 32 && !ifs.is_ascii() {
        for (i, sep) in text.match_indices(|c| ifs.contains(c)) {
            if !visit(i, sep) {
                break;
            }
        }
    } else {
        // The last byte identifies ASCII separators exactly. For UTF-8,
        // filter on the preceding byte too before decoding the scalar.
        let mut candidates = [false; 256];
        let mut prefix = [false; 64];
        if ifs.is_ascii() {
            for b in ifs.bytes() {
                candidates[b as usize] = true;
            }
        } else {
            for (i, b) in ifs.bytes().enumerate() {
                if ifs.is_char_boundary(i + 1) {
                    candidates[b as usize] = true;
                } else {
                    prefix[(b & 63) as usize] = true;
                }
            }
        }
        for (i, b) in text.bytes().enumerate() {
            if !candidates[b as usize] {
                continue;
            }
            let start = if b.is_ascii() {
                i
            } else {
                if !text.is_char_boundary(i + 1) || !prefix[(text.as_bytes()[i - 1] & 63) as usize]
                {
                    continue;
                }
                let c = text[..=i].chars().next_back().unwrap();
                if !ifs.contains(c) {
                    continue;
                }
                i + 1 - c.len_utf8()
            };
            if !visit(start, &text[start..=i]) {
                break;
            }
        }
    }
}

#[cold]
fn long_separators(text: &str, ifs: &str, mut visit: impl FnMut(usize, &str) -> bool) {
    // A few distinct scalars usually cover a record. Only index the
    // whole set if collisions or many distinct scalars cause long scans.
    let mut recent = [None; 64];
    let mut displaced = [None; 2];
    // Short records cannot repay an index, and hits near the front of
    // IFS cost less than a full scan. Count the bytes actually searched.
    let mut budget = ifs.len().saturating_mul(32).max(16 * 1024);
    let mut bits = Vec::new();
    for (i, c) in text.char_indices().filter(|&(i, c)| {
        let slot = &mut recent[c as usize % 64];
        if let Some((key, found)) = *slot
            && c == key
        {
            return found;
        }
        for entry in displaced {
            if let Some((key, found)) = entry
                && c == key
            {
                return found;
            }
        }
        // A collision near the end cannot pay for a new Unicode bitmap.
        if budget == 0 && (!bits.is_empty() || text.len() - i >= 128) {
            if bits.is_empty() {
                bits = delimiter_bits(ifs);
            }
            return bits
                .get(c as usize / 64)
                .is_some_and(|word| word & (1u64 << (c as u32 % 64)) != 0);
        }
        let mut scanned = 0;
        let found = if !c.is_ascii() && (text.len() - i < 128 || slot.is_none()) {
            // These probes cannot use the scan budget. Searching the
            // whole scalar avoids checking every shared UTF-8 final byte.
            ifs.contains(c)
        } else {
            let at = if c.is_ascii() {
                memchr::memchr(c as u8, ifs.as_bytes())
            } else {
                // A run of separators often hits near the start of IFS.
                // Check a short prefix before preparing a substring finder.
                let early = if matches!(slot, Some((_, true))) {
                    ifs.char_indices()
                        .take(8)
                        .find_map(|(i, key)| (key == c).then_some(i))
                } else {
                    None
                };
                early.or_else(|| separator_position(ifs.as_bytes(), c))
            };
            scanned = at.map_or(ifs.len(), |i| i + c.len_utf8());
            at.is_some()
        };
        if let Some(old) = slot.replace((c, found)) {
            // Each slot has one free first touch. Only charge evictions.
            budget = budget.saturating_sub(scanned);
            displaced = [Some(old), displaced[0]];
        }
        found
    }) {
        if !visit(i, &text[i..i + c.len_utf8()]) {
            break;
        }
    }
}

// UTF-8 scalars in the same range often share a prefix. Favor the
// last two bytes for filtering. The finder verifies the whole scalar.
fn separator_position(ifs: &[u8], c: char) -> Option<usize> {
    struct Suffix(u8, u8);
    impl memchr::arch::all::packedpair::HeuristicFrequencyRank for Suffix {
        fn rank(&self, byte: u8) -> u8 {
            if byte == self.0 {
                0
            } else if byte == self.1 {
                1
            } else {
                2
            }
        }
    }
    let mut bytes = [0; 4];
    let needle = c.encode_utf8(&mut bytes).as_bytes();
    let rank = Suffix(needle[needle.len() - 1], needle[needle.len() - 2]);
    // For a small set a cheap miss can cost less than building the finder.
    if ifs.len() <= 512 {
        memchr::memchr(rank.0, ifs)?;
    }
    memchr::memmem::FinderBuilder::new()
        .build_forward_with_ranker(rank, needle)
        .find(ifs)
}

fn delimiter_bits(ifs: &str) -> Vec<u64> {
    let mut bits = Vec::new();
    for c in ifs.chars() {
        let i = c as usize / 64;
        if i >= bits.len() {
            bits.resize(i + 1, 0);
        }
        bits[i] |= 1u64 << (c as u32 % 64);
    }
    bits
}

struct Fields<'a> {
    words: &'a mut Vec<String>,
    current: Field,
    globbing: Option<&'a crate::pattern::GlobOptions>,
    lookup: &'a dyn Fn(&str) -> Option<String>,
    error: Option<crate::expansion::Error>,
    present: bool,
    whitespace: bool,
}

impl Fields<'_> {
    fn emit(&mut self) {
        let current = std::mem::take(&mut self.current);
        if self.error.is_none() {
            self.error = current.finish(self.words, self.globbing, self.lookup).err();
        }
    }

    fn finish_field(&mut self) {
        if self.present {
            self.emit();
            self.present = false;
        }
        self.whitespace = false;
    }

    fn literal(&mut self, text: &str, active: bool) {
        if self.whitespace {
            self.finish_field();
        }
        self.present = true;
        self.current.push(text, active);
    }

    fn expansion(&mut self, text: &str, quoted: bool, ifs: &str) {
        if quoted {
            self.literal(text, false);
            return;
        }
        let mut start = 0;
        separators(text, ifs, |i, sep| {
            if start < i {
                self.literal(&text[start..i], true);
            }
            if is_ifs_whitespace(sep) {
                self.whitespace = true;
            } else {
                self.emit();
                self.present = false;
                self.whitespace = false;
            }
            start = i + sep.len();
            true
        });
        if start < text.len() {
            self.literal(&text[start..], true);
        }
    }
}

#[derive(Default)]
pub struct WordBuilder {
    parts: Vec<Part>,
    text: String,
    literal: bool,
}

impl WordBuilder {
    pub fn push(&mut self, c: char) {
        self.text.push(c);
        self.literal = true;
    }

    pub fn literal(&mut self, s: &str) {
        self.text.push_str(s);
        self.literal = true;
    }

    pub fn part(&mut self, part: Part) {
        if self.parts.is_empty() {
            self.parts.reserve_exact(1 + usize::from(self.literal));
        }
        self.flush();
        self.parts.push(part);
    }

    pub fn next_index(&self) -> usize {
        self.parts.len() + usize::from(self.literal)
    }
    pub fn quoted_group(&mut self, first: usize) {
        if self.parts.len() <= first + 1 {
            return;
        }
        let parts = &mut self.parts[first..];
        if parts
            .iter()
            .any(|p| matches!(p,Part::Parameter{name,..} if name=="@"))
        {
            for p in parts {
                if let Part::Parameter { name, quoted: true } = p
                    && is_identifier(name)
                {
                    *p = Part::QuotedWithAt(std::mem::take(name));
                }
            }
        }
    }

    pub fn reopen_brace(&mut self, close: usize) {
        self.parts[close] = Part::Pattern("}".into());
    }

    pub fn brace_parameter(&mut self) {
        if let Some(part @ Part::Parameter { .. }) = self.parts.last_mut()
            && let Part::Parameter { name, .. } = part
        {
            *part = Part::BraceParameter(std::mem::take(name));
        }
    }

    fn flush(&mut self) {
        if self.literal {
            self.parts.push(Part::Text(std::mem::take(&mut self.text)));
            self.literal = false;
        }
    }

    pub fn finish(mut self) -> Word {
        if self.parts.is_empty() {
            Word::Literal(self.text)
        } else {
            self.flush();
            Word::Expanded(parsed_parts(self.parts))
        }
    }
}

fn joined_case_list(values: &[String], env: &crate::expansion::Expansion<'_>) -> Part {
    let separator = env.ifs_separator();
    Part::Text(values.join(if separator.is_empty() {
        " "
    } else {
        &separator
    }))
}

fn resolved_operand(
    word: &mut Word,
    outer_quoted: bool,
    env: &mut crate::expansion::Expansion<'_>,
    joined_case_pattern: bool,
) -> Result<Part, crate::expansion::Error> {
    // Snapshot the fields before any later part can run `set --`. The
    // selected outer quote supplies one empty field for an absent list.
    if outer_quoted && !joined_case_pattern && word.single_parameter() == Some("@") {
        let values = env.session.positional.as_slice();
        return Ok(if values.is_empty() {
            Part::Text(String::new())
        } else {
            Part::Elements {
                values: values.to_vec(),
                at: true,
                quoted: true,
            }
        });
    }
    word.resolve_parts(env, !outer_quoted, joined_case_pattern)?;
    if outer_quoted && let Word::Expanded(parts) = word {
        // A quoted selected operand contributes an argument even if its only
        // expansion is an empty "$@". An empty suffix preserves live fields.
        parts.push(Part::Text(String::new()));
    }
    Ok(match std::mem::take(word) {
        Word::Literal(text) => Part::Text(text),
        other => Part::Nested(other),
    })
}
