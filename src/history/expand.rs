use crate::Session;
use std::{borrow::Cow, io};

struct CachedWords {
    address: usize,
    len: usize,
    extglob: bool,
    spans: Vec<(usize, usize)>,
}

#[derive(Default, Clone)]
pub(crate) struct Memory {
    substitution: Option<(String, String)>,
    search: String,
    matched_word: Option<String>,
}

#[derive(Default)]
pub(super) struct WordCache(std::cell::RefCell<Option<CachedWords>>);

impl Clone for WordCache {
    fn clone(&self) -> Self {
        // Cloning the history rows gives their strings new backing storage.
        Self::default()
    }
}

impl WordCache {
    pub(super) fn clear(&mut self) {
        *self.0.get_mut() = None;
    }

    pub(super) fn forget(&mut self, removed: &[String]) {
        if self.0.get_mut().as_ref().is_some_and(|saved| {
            removed
                .iter()
                .any(|line| line.as_ptr().addr() == saved.address)
        }) {
            self.clear();
        }
    }

    fn words(&self, line: &str, extglob: bool) -> std::cell::Ref<'_, [(usize, usize)]> {
        if self.0.borrow().as_ref().is_none_or(|saved| {
            saved.extglob != extglob
                || saved.address != line.as_ptr().addr()
                || saved.len != line.len()
        }) {
            *self.0.borrow_mut() = Some(CachedWords {
                address: line.as_ptr().addr(),
                len: line.len(),
                extglob,
                spans: crate::parser::history_designator_spans(line, extglob),
            });
        }
        std::cell::Ref::map(self.0.borrow(), |saved| {
            saved.as_ref().unwrap().spans.as_slice()
        })
    }
}

pub(crate) struct Expansion<'a> {
    pub text: Cow<'a, str>,
    pub print: bool,
}
fn error(s: &str) -> io::Error {
    io::Error::other(s)
}

fn select(s: &str, designator: &str, words: &[(usize, usize)]) -> io::Result<String> {
    if designator == "*" && words.len() < 2 {
        return Ok(String::new());
    }
    let last = words.len().saturating_sub(1);
    let index = |v: &str| match v {
        "^" => Ok(1),
        "$" => Ok(last),
        _ => v.parse::<usize>().map_err(|_| error("bad word specifier")),
    };
    let (lo, hi) = if designator == "*" {
        (1, last)
    } else if let Some(prefix) = designator.strip_suffix('*') {
        (index(prefix)?, last)
    } else if let Some((lo, hi)) = designator.split_once('-') {
        let lo = if lo.is_empty() { 0 } else { index(lo)? };
        if hi.is_empty() && lo == last {
            return Ok(String::new());
        }
        (
            lo,
            if hi.is_empty() {
                last.saturating_sub(1)
            } else {
                index(hi)?
            },
        )
    } else {
        let n = index(designator)?;
        (n, n)
    };
    if lo > hi || hi >= words.len() {
        return Err(error("bad word specifier"));
    }
    let mut chosen = String::with_capacity(words[hi].1 - words[lo].0);
    chosen.push_str(&s[words[lo].0..words[lo].1]);
    for &(start, end) in &words[lo + 1..hi + 1] {
        chosen.push(' ');
        chosen.push_str(&s[start..end]);
    }
    Ok(chosen)
}

fn take<'a>(s: &mut &'a str, f: impl Fn(char) -> bool) -> &'a str {
    let n = s.find(|c| !f(c)).unwrap_or(s.len());
    let (part, tail) = s.split_at(n);
    *s = tail;
    part
}
fn pop(s: &mut &str) -> Option<char> {
    let c = s.chars().next()?;
    *s = &s[c.len_utf8()..];
    Some(c)
}
fn field(s: &mut &str, delim: char) -> String {
    let mut out = String::new();
    while !s.starts_with('\n')
        && let Some(c) = pop(s)
    {
        if c == delim {
            break;
        }
        if c == '\\' && s.starts_with(delim) {
            pop(s);
            out.push(delim);
        } else {
            out.push(c);
        }
    }
    out
}
use crate::word::quote::single_quote as shell_quote;

fn substitute(value: &str, memory: &Memory, global: bool) -> io::Result<String> {
    let Some((old, new)) = &memory.substitution else {
        return Err(error("no previous substitution"));
    };
    let mut matches = value.match_indices(old.as_str());
    let Some((mut at, _)) = matches.next() else {
        return Err(error("substitution failed"));
    };
    let mut result = String::with_capacity(value.len() - old.len() + new.len());
    let mut start = 0;
    loop {
        result.push_str(&value[start..at]);
        result.push_str(new);
        start = at + old.len();
        if !global {
            break;
        }
        let Some((next, _)) = matches.next() else {
            break;
        };
        at = next;
    }
    result.push_str(&value[start..]);
    Ok(result)
}

fn replace_event_words(
    value: &str,
    memory: &Memory,
    global: bool,
    by_word: bool,
    extglob: bool,
) -> io::Result<String> {
    if !by_word {
        return substitute(value, memory, global);
    }
    let (old, new) = memory
        .substitution
        .as_ref()
        .ok_or_else(|| error("no previous substitution"))?;
    let mut result = String::new();
    let mut start = 0;
    for (a, b) in crate::parser::history_designator_spans(value, extglob) {
        if let Some(at) = value[a..b].find(old) {
            result.push_str(&value[start..a + at]);
            result.push_str(new);
            start = a + at + old.len();
        }
    }
    if start == 0 {
        return Err(error("substitution failed"));
    }
    result.push_str(&value[start..]);
    Ok(result)
}

fn remember(memory: &mut Memory, mut old: String, new: String) -> io::Result<()> {
    if old.is_empty() {
        old = memory
            .substitution
            .as_ref()
            .map_or(&memory.search, |s| &s.0)
            .clone();
        if old.is_empty() {
            return Err(error("no previous substitution"));
        }
    }
    let replacement = if new.contains('&') {
        let mut result = String::with_capacity(new.len());
        let mut chars = new.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\\' && chars.next_if_eq(&'&').is_some() {
                result.push('&');
            } else if c == '&' {
                result.push_str(&old);
            } else {
                result.push(c);
            }
        }
        result
    } else {
        new
    };
    memory.substitution = Some((old, replacement));
    Ok(())
}

pub(crate) fn expand<'a>(session: &mut Session, line: &'a str) -> io::Result<Expansion<'a>> {
    expand_line(session, line, None, None)
}

// Select words from the borrowed event before allocating the transformed output.
fn expand_event(
    value: &str,
    rest: &mut &str,
    memory: &mut Option<Box<Memory>>,
    words: &WordCache,
    extglob: bool,
    print: &mut bool,
) -> io::Result<String> {
    let mut input = *rest;
    let colon = input.starts_with(':');
    let candidate = if colon { &input[1..] } else { input };
    let mut value = if candidate.starts_with(['^', '$', '*', '%', '-'])
        || colon && candidate.starts_with(|c: char| c == '-' || c.is_ascii_digit())
    {
        input = candidate;
        let spec = if input.starts_with(['$', '*', '%']) {
            let (spec, rest) = input.split_at(1);
            input = rest;
            spec
        } else {
            let token = take(&mut input, |c| {
                c.is_ascii_digit() || matches!(c, '-' | '$' | '*' | '^')
            });
            if let Some(at) = token.find("--") {
                input = &candidate[at + 1..];
                &token[..at + 1]
            } else {
                token
            }
        };
        if spec == "%" {
            memory
                .as_deref()
                .and_then(|m| m.matched_word.clone())
                .unwrap_or_default()
        } else {
            select(value, spec, &words.words(value, extglob))?
        }
    } else {
        value.to_owned()
    };
    let mut quote = None;
    while input.starts_with(':') {
        pop(&mut input);
        let global = input.starts_with(['g', 'G', 'a']);
        let by_word = input.starts_with('G');
        if global {
            pop(&mut input);
        }
        let code = pop(&mut input).ok_or_else(|| error("missing history modifier"))?;
        value = match code {
            'p' => {
                *print = true;
                value
            }
            'q' | 'x' => {
                quote = Some(code);
                value
            }
            't' => value.rsplit('/').next().unwrap_or("").into(),
            'h' => value
                .rsplit_once('/')
                .map_or(value.as_str(), |(h, _)| h)
                .into(),
            'r' | 'e' => {
                if let Some(i) = value.rfind('.') {
                    if code == 'r' {
                        value.truncate(i);
                    } else {
                        value.drain(..i);
                    }
                }
                value
            }
            's' => {
                if input.starts_with(char::is_whitespace) {
                    break;
                }
                let Some(d) = pop(&mut input) else { break };
                let old = field(&mut input, d);
                let new = field(&mut input, d);
                let memory = memory.get_or_insert_with(Default::default);
                remember(memory, old, new)?;
                replace_event_words(&value, memory, global, by_word, extglob)?
            }
            '&' => replace_event_words(
                &value,
                memory
                    .as_deref()
                    .ok_or_else(|| error("no previous substitution"))?,
                global,
                by_word,
                extglob,
            )?,
            _ => return Err(error("unsupported history modifier")),
        };
    }
    *rest = input;
    Ok(match quote {
        Some('q') => shell_quote(&value),
        Some('x') => value
            .split([' ', '\t', '\n'])
            .map(shell_quote)
            .collect::<Vec<_>>()
            .join(" "),
        _ => value,
    })
}

pub(crate) fn expand_line<'a>(
    session: &mut Session,
    line: &'a str,
    quote: Option<char>,
    previous: Option<&str>,
) -> io::Result<Expansion<'a>> {
    expand_markers(session, line, quote, true, previous)
}

fn expand_markers<'a>(
    session: &mut Session,
    line: &'a str,
    mut quote: Option<char>,
    allow_quick: bool,
    previous: Option<&str>,
) -> io::Result<Expansion<'a>> {
    let chars = session.scalar_setting("histchars");
    let mut chars = chars.as_deref().unwrap_or("!^#").chars();
    let event = chars.next();
    let quick = chars.next();
    let comment = chars.next().unwrap_or('#');
    let unchanged = || Expansion {
        text: Cow::Borrowed(line),
        print: false,
    };
    let Some(event) = event else {
        return Ok(unchanged());
    };
    if allow_quick
        && quote.is_none()
        && let Some(q) = quick
        && let Some(rest) = line.strip_prefix(q)
    {
        let rewritten = format!("{event}{event}:s{q}{rest}");
        let expanded = expand_markers(session, &rewritten, quote, false, previous)?;
        return Ok(Expansion {
            text: Cow::Owned(expanded.text.into_owned()),
            print: expanded.print,
        });
    }
    if !line.contains(event) {
        return Ok(unchanged());
    }
    session.load_initial_history();
    let history = session.history.as_deref();
    let transient_words = WordCache::default();
    let saved_words = history.map_or(&transient_words, |h| &h.lines.words);
    let mut out = String::with_capacity(line.len());
    let mut input = line;
    let mut print = false;
    let mut expanded = false;
    let mut substitutions = Vec::new();
    while let Some(c) = pop(&mut input) {
        if quote == Some('$') {
            out.push(c);
            if !matches!(c, '\\' | '\'') {
                let end = memchr::memchr2(b'\\', b'\'', input.as_bytes()).unwrap_or(input.len());
                out.push_str(&input[..end]);
                input = &input[end..];
                continue;
            }
            if c == '\\'
                && let Some(next) = pop(&mut input)
            {
                out.push(next);
            } else if c == '\'' {
                quote = None;
            }
            continue;
        }
        if c == '$' && quote.is_none() && input.starts_with('\'') {
            input = &input[1..];
            out.push_str("$'");
            quote = Some('$');
            continue;
        }
        if c == '\\' && quote != Some('\'') {
            out.push(c);
            if let Some(next) = pop(&mut input) {
                out.push(next);
            }
            continue;
        }
        if c == '$' && quote != Some('\'') && input.starts_with('(') {
            out.push_str("$(");
            input = &input[1..];
            substitutions.push((quote.take(), Some(0usize)));
            continue;
        }
        if c == '`' && quote != Some('\'') {
            if substitutions
                .last()
                .is_some_and(|(_, depth)| depth.is_none())
            {
                quote = substitutions.pop().unwrap().0;
            } else {
                substitutions.push((quote.take(), None));
            }
            out.push(c);
            continue;
        }
        if quote.is_none()
            && let Some((_, Some(depth))) = substitutions.last_mut()
        {
            if c == '(' {
                *depth += 1;
            } else if c == ')' {
                if *depth == 0 {
                    quote = substitutions.pop().unwrap().0;
                } else {
                    *depth -= 1;
                }
                out.push(c);
                continue;
            }
        }
        if matches!(c, '\'' | '"') {
            if quote == Some(c) {
                quote = None;
            } else if quote.is_none() {
                quote = Some(c);
            }
            out.push(c);
            continue;
        }
        if c == comment
            && quote.is_none()
            && (out.is_empty()
                || out.ends_with(char::is_whitespace)
                || out.ends_with([';', '|', '&', '(', ')', '<', '>']))
        {
            out.push(c);
            out.push_str(input);
            break;
        }
        if c != event
            || quote == Some('\'')
            || input.is_empty()
            || input.starts_with(char::is_whitespace)
            || input.starts_with(['=', ';', '&', '|', '(', ')', '<', '>'])
            || out.ends_with('[') && !input.starts_with(event) && input.contains(']')
            || event == '!' && out.ends_with('$')
            || quote == Some('"') && (session.posix || input.starts_with('"'))
            || out.ends_with("${")
        {
            out.push(c);
            continue;
        }
        let hist = history.map_or(&[][..], |h| &h.lines[..]);
        let prev = || previous.or_else(|| hist.last().map(String::as_str));
        let event_start = input;
        let mut words = if previous.is_some() {
            &transient_words
        } else {
            saved_words
        };
        let value = if input.starts_with(['^', '$', '*', '%']) {
            prev()
        } else if input.starts_with(event) {
            pop(&mut input);
            prev()
        } else if let Some(tail) = input.strip_prefix('#') {
            input = tail;
            words = &transient_words;
            Some(out.as_str())
        } else if input.starts_with(':') {
            prev()
        } else if let Some(tail) = input.strip_prefix('?') {
            input = tail;
            let search = take(&mut input, |c| c != '?' && c != '\n');
            if input.starts_with('?') {
                pop(&mut input);
            }
            let memory = session
                .history_expansion
                .get_or_insert_with(Default::default);
            let needle = if search.is_empty() {
                memory.search.as_str()
            } else {
                search
            };
            if needle.is_empty() {
                return Err(error("no previous search"));
            }
            let result = hist
                .iter()
                .rev()
                .find_map(|s| s.rfind(needle).map(|at| (s.as_str(), at)));
            if let Some((entry, at)) = result {
                if !search.is_empty() && search != memory.search {
                    crate::session::copy_text(&mut memory.search, search);
                }
                memory.matched_word = words
                    .words(entry, session.shopt.glob.extglob)
                    .iter()
                    .copied()
                    .find(|&(start, end)| start <= at && at < end)
                    .map(|(start, end)| &entry[start..end])
                    .map(str::to_owned);
            }
            result.map(|(entry, _)| entry)
        } else if input.starts_with(|c: char| c.is_ascii_digit())
            || input
                .strip_prefix('-')
                .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
        {
            let negative = input.starts_with('-');
            if negative {
                pop(&mut input);
            }
            let n = take(&mut input, |c| c.is_ascii_digit())
                .parse::<usize>()
                .ok();
            n.and_then(|n| {
                if negative {
                    hist.len().checked_sub(n)
                } else {
                    n.checked_sub(history?.base().ok()? + 1)
                }
            })
            .and_then(|n| hist.get(n))
            .map(String::as_str)
        } else {
            let original = input;
            if input.starts_with('-') {
                pop(&mut input);
            }
            take(&mut input, |c| {
                Some(c) != quote
                    && !c.is_whitespace()
                    && !matches!(
                        c,
                        ':' | ';' | '|' | '&' | '(' | ')' | '<' | '>' | '^' | '$' | '*' | '%'
                    )
            });
            let mut prefix = &original[..original.len() - input.len()];
            // A dash followed by a word index starts a range even without a
            // colon (!cmd-2). Ordinary hyphens remain part of the event name.
            if let Some(at) = prefix
                .as_bytes()
                .windows(2)
                .position(|pair| pair[0] == b'-' && pair[1].is_ascii_digit())
                .or_else(|| prefix.strip_suffix('-').map(str::len))
                .filter(|&at| at != 0)
            {
                prefix = &original[..at];
                input = &original[at..];
            }
            if prefix.is_empty() {
                out.push(event);
                continue;
            }
            hist.iter()
                .rev()
                .find(|s| s.starts_with(prefix))
                .map(String::as_str)
        };
        let value = expand_event(
            value.ok_or_else(|| {
                error(&format!(
                    "{event}{}: event not found",
                    &event_start[..event_start.len() - input.len()]
                ))
            })?,
            &mut input,
            &mut session.history_expansion,
            words,
            session.shopt.glob.extglob,
            &mut print,
        )?;
        expanded = true;
        out.push_str(&value);
    }
    Ok(if expanded {
        Expansion {
            text: Cow::Owned(out),
            print,
        }
    } else {
        unchanged()
    })
}
