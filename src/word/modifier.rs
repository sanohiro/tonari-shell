use super::{Part, Word, array_elements_name, parameter};
use crate::expansion::{Error, Expansion};

#[derive(Clone, Debug)]
pub enum Modification {
    InvalidTransform(String),
    Replace {
        pattern: Word,
        replacement: Word,
        mode: ReplaceMode,
    },
    Slice {
        offset: Word,
        length: Option<Word>,
    },
    Prompt,
    Attributes,
    Assignment,
    Pairs {
        separate: bool,
    },
    Quote,
    Escapes,
    Case {
        direction: crate::pattern::CaseDirection,
        all: bool,
        pattern: Word,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplaceMode {
    First,
    All,
    Prefix,
    Suffix,
}

pub(super) enum Values {
    Scalar(String),
    Elements(Vec<String>, bool),
}
impl Values {
    pub(super) fn read(name: &str, env: &mut Expansion<'_>) -> Result<Self, Error> {
        if matches!(name, "@" | "*") {
            return Ok(Self::Elements(
                env.session.positional.as_slice().to_vec(),
                name == "@",
            ));
        }
        if let Some((base, at, keys)) = array_elements_name(name) {
            if !env.shadows(base) {
                let mut values = Vec::new();
                if env.session.append_array_fields(base, keys, &mut values) {
                    return Ok(Self::Elements(values, at));
                }
            }
            return Ok(Self::Elements(
                super::array_elements(base, keys, &|k| env.lookup(k)).unwrap_or_default(),
                at,
            ));
        }
        let v = value(name, env)?;
        if v.is_none() && env.session.nounset {
            return Err(env.missing(name, "unbound variable"));
        }
        Ok(Self::Scalar(v.unwrap_or_default()))
    }
    pub(super) fn map(self, quoted: bool, mut f: impl FnMut(String) -> String) -> Part {
        match self {
            Self::Scalar(s) => scalar_part(f(s), quoted),
            Self::Elements(elements, at) => Part::Elements {
                values: elements.into_iter().map(f).collect(),
                at,
                quoted,
            },
        }
    }
}

// Count UTF-8 leading bytes eight at a time. Every byte lane holds at most
// 16 ones and their sum fits in the high byte of the final multiplication.
fn utf8_count(bytes: &[u8]) -> usize {
    const ONES: u64 = 0x0101_0101_0101_0101;
    let (words, tail) = bytes.as_chunks::<8>();
    let mut total = 0;
    for chunk in words.chunks(16) {
        let mut lanes = 0u64;
        for word in chunk {
            let w = u64::from_ne_bytes(*word);
            lanes += ((!w >> 7) | (w >> 6)) & ONES;
        }
        total += (lanes.wrapping_mul(ONES) >> 56) as usize;
    }
    total + tail.iter().filter(|&&b| b & 0xc0 != 0x80).count()
}

// Count lead bytes even when a scalar straddles two blocks. A single
// non-ASCII character need not slow down the remaining ASCII blocks.
pub(crate) fn character_count(text: &str) -> usize {
    text.as_bytes()
        .chunks(1024)
        .map(|block| {
            if block.is_ascii() {
                block.len()
            } else {
                utf8_count(block)
            }
        })
        .sum()
}

pub(super) fn value(name: &str, env: &mut Expansion<'_>) -> Result<Option<String>, Error> {
    if let Some(reference) = name.strip_prefix('!')
        && env.session.is_nameref(reference)
    {
        return Ok(env
            .session
            .reference_name(reference)
            .ok()
            .map(|n| n.into_owned()));
    }
    if let Some((base, _, _)) = name.strip_prefix('#').and_then(array_elements_name)
        && !env.shadows(base)
    {
        if env.session.nounset && !env.session.initialized_array(base) && env.lookup(base).is_none()
        {
            return Err(env.missing(base, "unbound variable"));
        }
        if let Some(count) = env.session.referenced_array_len(base) {
            return Ok(Some(itoa::Buffer::new().format(count).to_owned()));
        }
    }
    if let Some(operand) = name.strip_prefix('#')
        && let Some((base, index)) = crate::session::array::subscript(operand)
        && !matches!(index, "@" | "*")
    {
        if env.session.is_associative(base) {
            let target = env.session.reference_name(base)?;
            if !env.session.has_assigned_value(&target) {
                if env.session.nounset && !env.session.initialized_array(&target) {
                    return Err(env.missing(operand, "unbound variable"));
                }
                return Ok(Some("0".to_owned()));
            }
            let key = env.expanded_key(index)?;
            if key.is_empty() {
                return Err(Error::discard(format!("[{index}]: bad array subscript")));
            }
            let value = env.session.assoc_value(base, &key);
            if value.is_none() && env.session.nounset && !env.session.initialized_array(&target) {
                return Err(env.missing(operand, "unbound variable"));
            }
            let count = value.map_or(0, character_count);
            return Ok(Some(itoa::Buffer::new().format(count).to_owned()));
        }
        let shadowed = env.shadows(base);
        let target = if shadowed {
            std::borrow::Cow::Borrowed(base)
        } else {
            env.session.reference_name(base)?
        };
        if target.contains('[') {
            if env.session.nounset {
                return Err(env.missing(operand, "unbound variable"));
            }
            return Ok(Some("0".to_owned()));
        }
        if !shadowed && !env.session.has_assigned_value(&target) {
            if env.session.nounset && !env.session.initialized_array(&target) {
                return Err(env.missing(operand, "unbound variable"));
            }
            return Ok(Some("0".to_owned()));
        }
        let i = match crate::Session::plain_decimal(index) {
            Some(n) => n,
            None => env.arithmetic(index)?,
        };
        return indexed_length(env, operand, index, base, &target, shadowed, i);
    }
    if let Some(text) = env.borrowed_scalar(name) {
        return Ok(Some(text.to_owned()));
    }
    if let Some(key) = name.strip_prefix('#')
        && !env.shadows(key)
        && let Some(n) = env
            .session
            .stored_char_count(key, !env.has_pending_assignments())
    {
        return Ok(Some(itoa::Buffer::new().format(n).to_owned()));
    }
    if let Some(text) = name
        .strip_prefix('#')
        .and_then(|key| env.borrowed_scalar(key))
    {
        let length = character_count(text);
        return Ok(Some(itoa::Buffer::new().format(length).to_owned()));
    }
    if let Some(reference) = name.strip_prefix('#')
        && env.session.is_nameref(reference)
        && !env.shadows(reference)
    {
        let target = env.session.reference_name(reference)?;
        if let Some((base, expr)) = crate::session::array::subscript(&target)
            && !matches!(expr, "@" | "*")
            && crate::Session::plain_decimal(expr).is_none()
            && !env.shadows(base)
        {
            // A stored subscript follows the data-expression rules of "$r".
            // Shell expansion would let a length query assign or run commands.
            // As in the direct form, an unassigned array evaluates nothing.
            if !env.session.has_assigned_value(base) {
                if env.session.nounset && !env.session.initialized_array(base) {
                    return Err(env.missing(&target, "unbound variable"));
                }
                return Ok(Some("0".to_owned()));
            }
            if env.session.is_associative(base) {
                // An empty key aborts the expansion, as `${#a[$k]}` does.
                let key = match crate::arithmetic::data_key(expr, env) {
                    Ok(key) => key,
                    Err("bad array subscript") => {
                        return Err(Error::discard(format!("[{expr}]: bad array subscript")));
                    }
                    Err(e) => return Err(Error::from(e).in_expression(expr)),
                };
                let value = env.session.assoc_value(base, &key);
                if value.is_none() && env.session.nounset && !env.session.initialized_array(base) {
                    return Err(env.missing(&target, "unbound variable"));
                }
                let count = value.map_or(0, character_count);
                return Ok(Some(itoa::Buffer::new().format(count).to_owned()));
            }
            let n = crate::arithmetic::stored_index(expr, env)
                .map_err(|e| e.error(expr, env.session, true))?;
            // The presence check above already covers a plain array.
            if env.session.is_nameref(base) {
                return value(&format!("#{base}[{n}]"), env);
            }
            return indexed_length(env, &target, expr, base, base, false, n);
        }
        if array_elements_name(&target).is_some()
            || crate::session::array::subscript(&target).is_some()
        {
            return value(&format!("#{target}"), env);
        }
    }
    if env.session.is_nameref(name) && !env.shadows(name) {
        let Some(target) = env.session.read_reference_name(name) else {
            return Ok(None);
        };
        if env.shadows(&target) {
            return Ok(env.lookup(&target));
        }
        if let Some((base, _, keys)) = array_elements_name(&target) {
            if env.shadows(base) {
                return Ok(if keys {
                    Some("0".into())
                } else {
                    env.lookup(base)
                });
            }
            let mut fields = Vec::new();
            if env.session.append_array_fields(base, keys, &mut fields) {
                return Ok((!fields.is_empty()).then(|| fields.join(&env.ifs_separator())));
            }
        }
        if let Some((base, expr)) = crate::session::array::subscript(&target)
            && !matches!(expr, "@" | "*")
        {
            let (base, expr) = (base.to_owned(), expr.to_owned());
            if env.shadows(&base) && expr == "0" {
                return Ok(env.lookup(&base));
            }
            if env.session.is_associative(&base) {
                let key = crate::arithmetic::data_key(&expr, env)
                    .map_err(|e| Error::from(e).in_expression(&expr))?;
                return Ok(env.session.assoc_value(&base, &key).map(str::to_owned));
            }
            let n = crate::arithmetic::stored_index(&expr, env)
                .map_err(|e| e.error(&expr, env.session, true))?;
            let Ok(index) = env.session.read_relative_index(&base, n) else {
                diagnostic!("{base}: bad array subscript");
                return Ok(None);
            };
            return Ok(env.session.element(&base, index));
        }
    }
    let expanded;
    let name = if let Some((base, index)) = crate::session::array::subscript(name) {
        if env.shadows(base) && index == "0" {
            return Ok(env.lookup(base));
        }
        if !matches!(index, "@" | "*") && env.session.is_associative(base) {
            let key = env.expanded_key(index)?;
            if key.is_empty() {
                diagnostic!("{base}: bad array subscript");
                return Ok(None);
            }
            return Ok(env.session.assoc_value(base, &key).map(str::to_owned));
        }
        if !matches!(index, "@" | "*") && crate::Session::plain_decimal(index).is_none() {
            let i = env.arithmetic(index)?;
            if env.shadows(base) && i < 0 {
                diagnostic!("{base}: bad array subscript");
                return Ok(None);
            }
            if !env.shadows(base)
                && crate::word::is_identifier(base)
                && !env.session.is_nameref(base)
                && let Ok(index) = env.session.read_relative_index(base, i)
            {
                return Ok(env.session.element(base, index));
            }
            expanded = format!("{base}[{i}]");
            &expanded
        } else {
            name
        }
    } else {
        name
    };
    Ok(parameter(
        name,
        &|k| env.lookup(k),
        env.session.positional.as_slice(),
    ))
}

fn as_number(word: &mut Word, env: &mut Expansion<'_>) -> Result<i64, Error> {
    if let Word::Literal(s) = word
        && let Some(n) = crate::Session::plain_decimal(s.trim_ascii())
    {
        return Ok(n);
    }
    let text = env.scalar(std::mem::take(word))?;
    env.arithmetic_value(&text)
}

pub(super) fn scalar_part(text: String, quoted: bool) -> Part {
    if quoted {
        Part::Text(text)
    } else {
        Part::Unquoted(text)
    }
}

// Attribute transformations describe the target variable of a nameref.
fn attribute_base<'a>(
    name: &'a str,
    elements: Option<(&'a str, bool, bool)>,
    session: &crate::Session,
) -> std::borrow::Cow<'a, str> {
    let base = elements
        .map(|(base, _, _)| base)
        .or_else(|| crate::session::array::subscript(name).map(|(base, _)| base))
        .unwrap_or(name);
    session.reference_name(base).unwrap_or_else(|e| {
        diagnostic!("warning: {base}: {e}");
        std::borrow::Cow::Borrowed(base)
    })
}

fn assignment(name: &str, quoted: bool, env: &mut Expansion<'_>) -> Result<Part, Error> {
    let elements = array_elements_name(name);
    let fields = if matches!(name, "@" | "*") {
        let args = env.session.positional.as_slice();
        if args.is_empty() {
            Vec::new()
        } else {
            ["set".to_owned(), "--".to_owned()]
                .into_iter()
                .chain(
                    args.iter()
                        .map(|s| super::quote::parameter_quote(s, env.session)),
                )
                .collect()
        }
    } else {
        let resolved = attribute_base(name, elements, env.session);
        let base = resolved.as_ref();
        if let Some(text) = env.temporary_scalar(base)
            && (elements.is_some() || name == base)
        {
            return Ok(scalar_part(
                format!(
                    "declare -x {base}={}",
                    super::quote::parameter_quote(text, env.session)
                ),
                quoted,
            ));
        }
        if elements.is_some()
            && let Some(fields) = env.session.array_declaration_fields(base)
        {
            fields
        } else if let Some((flags, _)) = env.session.attributes(base) {
            let key = if elements.is_some() { base } else { name };
            let quoted_value = if let Some(s) = env.borrowed_scalar(key) {
                Some(super::quote::parameter_quote(s, env.session))
            } else {
                value(key, env)?.map(|s| super::quote::parameter_quote(&s, env.session))
            };
            let mut fields = Vec::new();
            if !flags.is_empty() {
                fields.extend(["declare".to_owned(), format!("-{flags}")]);
            }
            if let Some(text) = quoted_value {
                fields.push(format!("{base}={text}"));
            } else if !fields.is_empty() {
                fields.push(base.to_owned());
            }
            if elements.is_some() && !fields.is_empty() {
                return Ok(scalar_part(fields.join(" "), quoted));
            }
            fields
        } else {
            Vec::new()
        }
    };
    if name == "@" || elements.is_some_and(|(_, at, _)| at) {
        return Ok(Part::Elements {
            values: fields,
            at: true,
            quoted,
        });
    }
    Ok(scalar_part(fields.join(" "), quoted))
}

impl Modification {
    pub(super) fn evaluate(
        &mut self,
        name: &str,
        quoted: bool,
        env: &mut Expansion<'_>,
        element_subject: Option<String>,
    ) -> Result<Part, Error> {
        let scalar = |s| scalar_part(s, quoted);
        match self {
            Self::InvalidTransform(text) => {
                if matches!(name, "@" | "*") || array_elements_name(name).is_some() {
                    if let Values::Elements(values, at) = Values::read(name, env)?
                        && values.is_empty()
                    {
                        return Ok(Part::Elements { values, at, quoted });
                    }
                } else if value(name, env)?.is_none() {
                    if env.session.nounset {
                        return Err(env.missing(name, "unbound variable"));
                    }
                    return Ok(scalar(String::new()));
                }
                Err(env.missing(text, "bad substitution"))
            }
            Self::Replace {
                pattern,
                replacement,
                mode,
            } => {
                // Dynamic operands can change the subject. Lists always
                // need their fields, even with a fixed pattern.
                let snapshot = match element_subject {
                    Some(s) => Some(Values::Scalar(s)),
                    None if !pattern.fixed_parts()
                        || !replacement.fixed_parts()
                        || matches!(name, "@" | "*")
                        || array_elements_name(name).is_some() =>
                    {
                        Some(Values::read(name, env)?)
                    }
                    None => None,
                };
                let pattern = env.pattern(std::mem::take(pattern))?;
                replacement.resolve(env)?;
                let replacement = std::mem::take(replacement);
                let lookup = |k: &str| env.lookup(k);
                let positional = env.session.positional.as_slice();
                let replacement = if env.session.shopt.patsub_replacement {
                    replacement.replacement(&lookup, positional)
                } else {
                    replacement.scalar(&lookup, positional)
                };
                // The operands have been resolved. An empty field list
                // never invokes a replacement mapper.
                if let Some(Values::Elements(ref elements, at)) = snapshot
                    && elements.is_empty()
                {
                    return Ok(Part::Elements {
                        values: Vec::new(),
                        at,
                        quoted,
                    });
                }
                let _locale = crate::pattern::parameter_locale(env.session, &pattern);
                let compiled = crate::pattern::ParameterPattern::new(
                    &pattern,
                    env.session.shopt.glob.extglob,
                    env.session
                        .shopt
                        .nocasematch
                        .then(|| env.session.character_locale()),
                );
                let literal = compiled.fold.is_none()
                    && compiled.group.is_none()
                    && !pattern.is_empty()
                    && !crate::pattern::has_magic(&pattern, false);
                if literal
                    && snapshot.is_none()
                    && let Some(text) = env.borrowed_scalar(name)
                {
                    return Ok(scalar(super::replace::literal(
                        text,
                        &crate::pattern::unescape(&pattern),
                        &replacement,
                        *mode,
                        env.session.shopt.patsub_replacement,
                    )));
                }
                let values = match snapshot {
                    Some(values) => values,
                    None => Values::read(name, env)?,
                };
                if literal
                    && matches!(values, Values::Elements(..))
                    && !crate::pattern::trailing_escape(&pattern)
                {
                    let needle = crate::pattern::unescape(&pattern);
                    return Ok(values.map(
                        quoted,
                        super::replace::literal_mapper(
                            &needle,
                            &replacement,
                            *mode,
                            env.session.shopt.patsub_replacement,
                        ),
                    ));
                }
                Ok(values.map(
                    quoted,
                    super::replace::substitution_mapper(
                        &compiled,
                        &replacement,
                        *mode,
                        env.session.shopt.patsub_replacement,
                    ),
                ))
            }
            Self::Case {
                direction,
                all,
                pattern,
            } => {
                let snapshot = match element_subject {
                    Some(s) => Some(Values::Scalar(s)),
                    None => (!pattern.fixed_parts())
                        .then(|| Values::read(name, env))
                        .transpose()?,
                };
                let pattern = match std::mem::take(pattern) {
                    Word::Literal(text) if text.is_empty() => String::new(),
                    word => env.extended_pattern(word)?,
                };
                let _locale = crate::pattern::parameter_locale(env.session, &pattern);
                // Bash matches case-modification patterns with extended
                // patterns enabled, whatever the extglob setting.
                let filter = crate::pattern::extended::Compiled::case_filter(pattern, true);
                let locale = env.session.character_locale();
                let direction = *direction;
                let all = *all;
                // Bash applies the locale's single-character case conversion.
                // In particular an uppercase expansion never grows into two letters.
                if snapshot.is_none()
                    && let Some(text) = env.borrowed_scalar(name)
                {
                    return Ok(scalar(crate::pattern::convert_chars(
                        text.into(),
                        direction,
                        all,
                        filter.as_ref(),
                        locale,
                    )));
                }
                let values = match snapshot {
                    Some(v) => v,
                    None => Values::read(name, env)?,
                };
                Ok(values.map(quoted, |s| {
                    crate::pattern::convert_chars(s.into(), direction, all, filter.as_ref(), locale)
                }))
            }
            Self::Assignment => assignment(name, quoted, env),
            Self::Quote | Self::Pairs { .. } | Self::Escapes => {
                if let Self::Pairs { separate } = self
                    && let Some((base, at, false)) = array_elements_name(name)
                {
                    let base = attribute_base(base, None, env.session);
                    if env.temporary_scalar(&base).is_none()
                        && let Some(values) = env.session.array_pair_fields(&base, *separate)
                    {
                        return Ok(Part::Elements { values, at, quoted });
                    }
                }
                let transform = |text: &str, session: &crate::Session| -> Result<String, Error> {
                    if !matches!(self, Self::Escapes) {
                        Ok(super::quote::parameter_quote(text, session))
                    } else {
                        crate::parser::ansi_string(text).map_err(|e| Error::from(e.message()))
                    }
                };
                if let Some(text) = env.borrowed_scalar(name) {
                    return Ok(scalar(transform(text, env.session)?));
                }
                let values = if array_elements_name(name).is_some() || matches!(name, "@" | "*") {
                    Values::read(name, env)?
                } else if let Some(text) = value(name, env)? {
                    Values::Scalar(text)
                } else if env.session.nounset {
                    return Err(env.missing(name, "unbound variable"));
                } else {
                    return Ok(scalar(String::new()));
                };
                match values {
                    Values::Scalar(text) => Ok(scalar(transform(&text, env.session)?)),
                    Values::Elements(values, at) => Ok(Part::Elements {
                        values: values
                            .into_iter()
                            .map(|s| transform(&s, env.session))
                            .collect::<Result<_, _>>()?,
                        at,
                        quoted,
                    }),
                }
            }
            Self::Attributes => {
                if matches!(name, "@" | "*") {
                    return Ok(Part::Elements {
                        values: vec![String::new(); env.session.positional.as_slice().len()],
                        at: name == "@",
                        quoted,
                    });
                }
                let elements = array_elements_name(name);
                let resolved = attribute_base(name, elements, env.session);
                let base = resolved.as_ref();
                if env.temporary_scalar(base).is_some() && (elements.is_some() || name == base) {
                    return Ok(scalar("x".to_owned()));
                }
                let (flags, assigned_array) = env.session.attributes(base).unwrap_or_default();
                let stored_len = env.session.stored_array_len(base);
                if env.session.nounset
                    && elements.is_none()
                    && !(crate::session::array::subscript(name).is_none()
                        && stored_len.is_some_and(|n| n > 0))
                {
                    value(name, env)?.ok_or_else(|| env.missing(name, "unbound variable"))?;
                }
                if let Some((_, at, _)) = elements {
                    let count = if let Some(len) = stored_len {
                        if !assigned_array && len == 0 && !flags.is_empty() {
                            1
                        } else {
                            len
                        }
                    } else if flags.is_empty() {
                        0
                    } else if let Values::Elements(values, _) = Values::read(name, env)? {
                        values.len().max(1)
                    } else {
                        unreachable!()
                    };
                    return Ok(Part::Elements {
                        values: vec![flags; count],
                        at,
                        quoted,
                    });
                }
                Ok(scalar(flags))
            }
            Self::Prompt => {
                let status = env.status();
                Ok(Values::read(name, env)?.map(quoted, |v| {
                    crate::prompt::render_text(env.session, v, status)
                }))
            }
            Self::Slice { offset, length } => {
                if let Some(subject) = element_subject {
                    let start = as_number(offset, env)?;
                    return scalar_slice(&subject, start, length, env, None, quoted);
                }
                // A constant or stored decimal variable cannot modify the subject.
                // Its cached character count also establishes a byte offset for ASCII.
                let bound = |w: &Word| {
                    let raw = w.as_literal()?.trim_matches([' ', '\t', '\n', '\r']);
                    crate::Session::plain_decimal(raw).or_else(|| {
                        super::is_identifier(raw)
                            .then(|| {
                                env.borrowed_scalar(raw)
                                    .and_then(crate::Session::plain_decimal)
                            })
                            .flatten()
                    })
                };
                if let (Some(start), Some(len)) = (
                    bound(offset),
                    length.as_ref().map_or(Some(None), |w| bound(w).map(Some)),
                ) && let Some(text) = env
                    .borrowed_scalar(name)
                    .or_else(|| env.session.positional_value(name))
                {
                    let part = stored_slice(text, start, len, || {
                        if env.shadows(name) {
                            return None;
                        }
                        if name.starts_with(|c: char| c.is_ascii_digit()) {
                            return env.session.positional_slice_count(name);
                        }
                        env.session
                            .stored_char_count(name, !env.has_pending_assignments())
                    })?;
                    return Ok(scalar(part.to_owned()));
                }
                // Nonconstant bounds can assign to the parameter being sliced.
                // Snapshot ordinary scalars before either arithmetic expression.
                if !matches!(name, "@" | "*") && array_elements_name(name).is_none() {
                    let Some(before) = value(name, env)? else {
                        if env.session.nounset {
                            return Err(env.missing(name, "unbound variable"));
                        }
                        return Ok(scalar(String::new()));
                    };
                    let start = as_number(offset, env)?;
                    return scalar_slice(&before, start, length, env, None, quoted);
                }
                if let Some((base, at, false)) = array_elements_name(name) {
                    let target = env.session.reference_name(base)?;
                    if env.shadows(base) || !env.session.array_parameter(&target) {
                        let text = env.lookup(base);
                        if let Some(text) = text {
                            let start = as_number(offset, env)?;
                            return scalar_slice(&text, start, length, env, Some(at), quoted);
                        }
                    }
                }
                let start = as_number(offset, env)?;
                {
                    let at = array_elements_name(name).map_or(name == "@", |(_, at, _)| at);
                    if length.is_some() {
                        let max = if let Some((base, _, _)) = array_elements_name(name) {
                            let target = env.session.reference_name(base)?;
                            if env.session.is_associative(&target) {
                                env.session.stored_array_len(&target).unwrap_or(0) as i64
                            } else {
                                env.session.last_index(&target).unwrap_or(-1)
                            }
                        } else {
                            env.session.positional.len() as i64 + 1
                        };
                        let min = if matches!(name, "@" | "*") {
                            -max
                        } else {
                            -max.saturating_add(1)
                        };
                        if start < min || start > max {
                            return Ok(Part::Elements {
                                values: Vec::new(),
                                at,
                                quoted,
                            });
                        }
                    }
                    let len = length.as_mut().map(|w| as_number(w, env)).transpose()?;
                    if len.is_some_and(|n| n < 0) {
                        return Err(Error::discard_line("negative array slice length"));
                    }
                    let count = len.map_or(usize::MAX, |n| n as usize);
                    let (values, at) = if let Some((base, at, keys)) = array_elements_name(name) {
                        if !keys
                            && !env.has_pending_assignments()
                            && let Some(values) =
                                env.session.stored_indexed_slice(base, start, count)
                        {
                            return Ok(Part::Elements { values, at, quoted });
                        }
                        if env.session.is_associative(base) {
                            if !env.shadows(base)
                                && let Some(values) = env
                                    .session
                                    .stored_associative_slice(base, start, count, keys)
                            {
                                return Ok(Part::Elements { values, at, quoted });
                            }
                            let values = super::array_elements(base, keys, &|k| env.lookup(k))
                                .unwrap_or_default();
                            let offset = if start < 0 {
                                (values.len() as i64).saturating_add(start)
                            } else {
                                start.saturating_sub(1).max(0)
                            };
                            let values = if offset < -1 {
                                Vec::new()
                            } else {
                                values
                                    .into_iter()
                                    .skip(offset.max(0) as usize)
                                    .take(count)
                                    .collect()
                            };
                            return Ok(Part::Elements { values, at, quoted });
                        }
                        let target = env.session.reference_name(base)?;
                        let indexes = env.session.indices(&target);
                        let start = crate::session::array::absolute_index(start, || {
                            indexes.last().copied()
                        });
                        let values = start.map_or_else(Vec::new, |start| {
                            let begin = indexes.partition_point(|&i| i < start);
                            indexes[begin..]
                                .iter()
                                .take(count)
                                .filter_map(|&i| {
                                    if keys {
                                        Some(i.to_string())
                                    } else if env.has_pending_assignments() {
                                        env.lookup(&format!("{base}[{i}]"))
                                    } else {
                                        env.session.element(&target, i)
                                    }
                                })
                                .collect()
                        });
                        (values, at)
                    } else {
                        let start = if start < 0 {
                            (env.session.positional.len() as i64 + 1).saturating_add(start)
                        } else {
                            start
                        };
                        let values = if start < 0 {
                            Vec::new()
                        } else {
                            std::iter::once(&env.session.arg0)
                                .chain(env.session.positional.as_slice().iter())
                                .skip(start as usize)
                                .take(count)
                                .cloned()
                                .collect()
                        };
                        (values, name == "@")
                    };
                    Ok(Part::Elements { values, at, quoted })
                }
            }
        }
    }
}

pub(crate) fn stored_slice(
    text: &str,
    start: i64,
    len: Option<i64>,
    count: impl FnOnce() -> Option<usize>,
) -> Result<&str, Error> {
    if start.unsigned_abs() > text.len() as u64 {
        return Ok("");
    }
    // A short slice should not prime a full character count on a cold value.
    let span = start.unsigned_abs().max(len.unwrap_or(0).unsigned_abs());
    if text.len() >= 256
        && span >= (text.len() / 8) as u64
        && let Some(count) = count()
    {
        let end = count as i64;
        let from = if start < 0 { end + start } else { start };
        if from < 0 || from > end {
            return Ok("");
        }
        let to = match len {
            None => end,
            Some(n) if n < 0 && end + n < from => {
                return Err(Error::discard_line("negative substring length"));
            }
            Some(n) if n < 0 => end + n,
            Some(n) => from.saturating_add(n).min(end),
        };
        if count == text.len() {
            return Ok(&text[from as usize..to as usize]);
        }
        // With a known scalar count either end can locate the
        // same boundary. Reuse the first cut for short slices.
        if from == to {
            return Ok("");
        }
        let offset = if from > end - from { from - end } else { from };
        let size = (to != end).then_some(if end - to < to - from {
            to - end
        } else {
            to - from
        });
        return substring(text, offset, size);
    }
    substring(text, start, len)
}

fn character_boundary(s: &str, n: i64) -> Option<usize> {
    // Positive bounds only need the requested prefix. Negative bounds
    // count from the far end, independent of the UTF-8 byte width.
    let mut left = n.unsigned_abs() as usize;
    let mut rest = s;
    // Each remaining scalar needs at least one byte. Consume that many
    // bytes rounded inward, then locate only the missing scalars.
    while left >= 32 {
        if left > rest.len() {
            return None;
        }
        if n < 0 {
            let mut cut = rest.len() - left;
            while !rest.is_char_boundary(cut) {
                cut += 1;
            }
            left -= character_count(&rest[cut..]);
            rest = &rest[..cut];
        } else {
            let mut cut = left;
            while !rest.is_char_boundary(cut) {
                cut -= 1;
            }
            left -= character_count(&rest[..cut]);
            rest = &rest[cut..];
        }
    }
    if left > rest.len() {
        return None;
    }
    let part = if n < 0 {
        &rest.as_bytes()[rest.len() - left..]
    } else {
        &rest.as_bytes()[..left]
    };
    if part.is_ascii() {
        return Some(if n < 0 {
            rest.len() - left
        } else {
            s.len() - rest.len() + left
        });
    }
    if n < 0 {
        rest.char_indices().rev().nth(left - 1).map(|(i, _)| i)
    } else {
        rest.char_indices()
            .nth(left - 1)
            .map(|(i, c)| s.len() - rest.len() + i + c.len_utf8())
    }
}

fn scalar_slice(
    text: &str,
    offset: i64,
    length: &mut Option<Word>,
    env: &mut Expansion<'_>,
    list: Option<bool>,
    quoted: bool,
) -> Result<Part, Error> {
    let Some(start) = character_boundary(text, offset) else {
        return Ok(if let Some(at) = list {
            Part::Elements {
                values: Vec::new(),
                at,
                quoted,
            }
        } else {
            scalar_part(String::new(), quoted)
        });
    };
    let len = length.as_mut().map(|w| as_number(w, env)).transpose()?;
    Ok(scalar_part(
        substring_from(text, start, len)?.to_owned(),
        quoted,
    ))
}

pub(crate) fn substring(v: &str, start: i64, len: Option<i64>) -> Result<&str, Error> {
    let Some(start) = character_boundary(v, start) else {
        return Ok("");
    };
    substring_from(v, start, len)
}

fn substring_from(v: &str, start: usize, len: Option<i64>) -> Result<&str, Error> {
    let end = match len {
        None => v.len(),
        Some(n) if n < 0 => character_boundary(v, n)
            .filter(|&end| end >= start)
            .ok_or_else(|| Error::discard_line("negative substring length"))?,
        Some(n) => character_boundary(&v[start..], n).map_or(v.len(), |i| start + i),
    };
    Ok(&v[start..end])
}

// The length of an indexed element whose array was found assigned.
fn indexed_length(
    env: &mut Expansion<'_>,
    operand: &str,
    index: &str,
    base: &str,
    target: &str,
    shadowed: bool,
    i: i64,
) -> Result<Option<String>, Error> {
    let resolved = if i < 0 {
        let resolved = if shadowed {
            Err(crate::session::SUBSCRIPT_RANGE)
        } else {
            env.session.read_relative_index(target, i)
        };
        let Ok(resolved) = resolved else {
            if env.session.nounset && !env.session.initialized_array(target) {
                return Err(env.missing(operand, "unbound variable"));
            }
            return Err(Error::discard(format!("[{index}]: bad array subscript")));
        };
        resolved
    } else {
        i
    };
    let count = if shadowed {
        if resolved == 0 {
            env.lookup(base).as_deref().map(character_count)
        } else {
            None
        }
    } else if let Some(elem) = env.session.stored_indexed_element(target, resolved) {
        elem.map(character_count)
    } else if resolved == 0
        && let Some(scalar) = env.session.stored_scalar(target)
    {
        Some(character_count(scalar))
    } else {
        env.session
            .element(target, resolved)
            .as_deref()
            .map(character_count)
    };
    if count.is_none() && env.session.nounset && !env.session.initialized_array(target) {
        return Err(env.missing(operand, "unbound variable"));
    }
    let count = count.unwrap_or(0);
    Ok(Some(itoa::Buffer::new().format(count).to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_lanes_match_scalar_count_across_block_edges() {
        let data = "a雪🚀é".repeat(375);
        for start in 0..10 {
            let suffix: String = data.chars().skip(start).collect();
            for n in [0, 1, 7, 8, 15, 16, 31, 127, 128, 129, 511, 1023, 1024] {
                let end = suffix
                    .char_indices()
                    .nth(n)
                    .map_or(suffix.len(), |(i, _)| i);
                assert_eq!(character_count(&suffix[..end]), n);
            }
        }
    }

    #[test]
    fn substring_boundaries_match_scalar_offsets_in_both_directions() {
        for value in [
            "a".repeat(2049) + "é雪🚀",
            "🚀雪éa".repeat(777),
            "🚀".repeat(1025),
        ] {
            let offsets: Vec<_> = value
                .char_indices()
                .map(|(i, _)| i)
                .chain([value.len()])
                .collect();
            for (n, &offset) in offsets.iter().enumerate() {
                assert_eq!(character_boundary(&value, n as i64), Some(offset));
                let back = offsets.len() - 1 - n;
                if back != 0 {
                    assert_eq!(character_boundary(&value, -(back as i64)), Some(offset));
                }
            }
            for n in [offsets.len() as i64, i64::MAX] {
                assert_eq!(character_boundary(&value, n), None);
                assert_eq!(character_boundary(&value, -n), None);
            }
        }
    }

    use crate::parser::{Command, parse};

    fn expand(source: &str, env: &mut Expansion<'_>) -> Vec<String> {
        let words = match parse(source).unwrap().remove(0).command {
            Command::Simple(words) => words.into_vec(),
            Command::Pipeline(pipeline) => pipeline.into_vec().remove(0).words,
            _ => panic!(),
        };
        words
            .into_iter()
            .flat_map(|w| env.fields(w).unwrap())
            .collect()
    }

    #[test]
    fn scalar_slices_use_character_offsets_and_array_slices_keep_fields() {
        let mut session = crate::Session::default();
        session.assign("v", "é🌸abcdef");
        session.assign_element("a", 2, "first".into());
        session.assign_element("a", 5, "two words".into());
        session.assign_element("a", 8, "".into());
        let captured = std::cell::Cell::new(None);
        let mut env = Expansion::new(&mut session, 0, &captured);
        assert_eq!(
            expand(r#"printf "${v:$((${#v}-7)):2}" "${a[@]:3:2}" "#, &mut env),
            ["printf", "🌸a", "two words", ""]
        );
    }

    #[test]
    fn replacement_keeps_pattern_quotes_and_expands_only_unquoted_ampersands() {
        let mut session = crate::Session::default();
        session.assign("v", "axab");
        let captured = std::cell::Cell::new(None);
        let mut env = Expansion::new(&mut session, 0, &captured);
        assert_eq!(
            expand(
                r#"p "${v//a/[&]}" "${v/#a/'&'}" "${v/%b/end}" "${v/a?/-}" "#,
                &mut env
            ),
            ["p", "[a]x[a]b", "&xab", "axaend", "-ab"]
        );
    }

    #[test]
    fn trims_every_array_element_independently() {
        let mut session = crate::Session::default();
        session.replace_array(
            "a",
            vec!["issue\tIssue details".into(), "pr\tReview".into()],
        );
        session.assign("tab", "\t");
        let captured = std::cell::Cell::new(None);
        let mut env = Expansion::new(&mut session, 0, &captured);
        assert_eq!(
            expand(r#"p "${a[@]%%$tab*}" "#, &mut env),
            ["p", "issue", "pr"]
        );
    }
}
