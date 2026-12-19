use crate::{Flow, Session, arithmetic, builtins, pattern, word::Word};
use std::ffi::CString;

#[derive(Clone, Debug)]
pub enum Expr {
    Word(Word),
    Unary(Box<(&'static str, Word)>),
    Binary(Box<(Word, &'static str, Word)>),
    StaticGlob(std::rc::Rc<StaticGlob>),
    StaticRegex(Box<(Word, String, Option<String>)>),
    Not(Box<Expr>),
    And(Box<[Expr]>),
    Or(Box<[Expr]>),
}

#[cfg(all(test, target_pointer_width = "64"))]
const _: () = assert!(std::mem::size_of::<Expr>() == 24);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GlobOp {
    Eq,
    EqEq,
    Ne,
}

impl GlobOp {
    fn from_str(op: &'static str) -> Self {
        match op {
            "=" => Self::Eq,
            "!=" => Self::Ne,
            _ => Self::EqEq,
        }
    }
    fn as_str(self) -> &'static str {
        match self {
            Self::Eq => "=",
            Self::EqEq => "==",
            Self::Ne => "!=",
        }
    }
}

#[derive(Debug)]
pub struct StaticGlob {
    pub(crate) left: Word,
    op: GlobOp,
    pattern: Box<str>,
    compiled: pattern::extended::StaticMatcher,
}

impl StaticGlob {
    fn matches(&self, left: &str, source: &str, session: &Session) -> bool {
        self.compiled.matches(left, source, true, session)
    }
}

impl Expr {
    pub(crate) fn unary(operator: &'static str, word: Word) -> Self {
        Self::Unary(Box::new((operator, word)))
    }

    pub(crate) fn binary(left: Word, operator: &'static str, right: Word) -> Self {
        use crate::word::Part;
        let fixed = match &right {
            Word::Literal(_) => true,
            Word::Expanded(parts) => parts
                .iter()
                .all(|p| matches!(p, Part::Pattern(_) | Part::Unquoted(_) | Part::Text(_))),
            Word::Declaration(_) => false,
        };
        if matches!(operator, "=" | "==" | "!=") && fixed && right.as_literal().is_none() {
            let pattern = right.extended_pattern(&|_| None, &[]);
            return Self::StaticGlob(std::rc::Rc::new(StaticGlob {
                left,
                op: GlobOp::from_str(operator),
                pattern: pattern.into(),
                compiled: Default::default(),
            }));
        }
        if operator == "=~" && fixed {
            let quoted = right.clone().regex(&|_| None, &[]);
            let plain = right.scalar(&|_| None, &[]);
            let plain = (plain != quoted).then_some(plain);
            return Self::StaticRegex(Box::new((left, quoted, plain)));
        }
        Self::Binary(Box::new((left, operator, right)))
    }
}

pub fn evaluate(expr: &Expr, session: &mut Session, mut status: u8) -> Flow {
    match condition(expr, session, &mut status) {
        Ok(value) => Flow::Continue(u8::from(!value)),
        Err(flow) => flow,
    }
}

fn trace(session: &mut Session, status: u8, words: &[&str]) {
    if session.xtrace {
        crate::execute::trace_line(session, status, |line| {
            line.push_str("[[");
            for (index, word) in words.iter().enumerate() {
                line.push(' ');
                if index == 1 && words.len() == 3 {
                    line.push_str(word);
                } else {
                    line.push_str(&crate::execute::trace_word(word));
                }
            }
            line.push_str(" ]]");
        });
    }
}

fn condition(expr: &Expr, session: &mut Session, status: &mut u8) -> Result<bool, Flow> {
    use Expr::*;
    fn operand<'a>(
        s: &mut Session,
        word: &'a crate::word::Word,
        status: &mut u8,
    ) -> Result<std::borrow::Cow<'a, str>, Flow> {
        if let Some(text) = word.as_literal() {
            return Ok(std::borrow::Cow::Borrowed(text));
        }
        if let Some(text) = word.stored_parameter(s) {
            return Ok(std::borrow::Cow::Owned(text.to_owned()));
        }
        crate::eval::expand_case(s, word.clone(), status, false).map(std::borrow::Cow::Owned)
    }
    fn error(message: impl std::fmt::Display) -> Flow {
        diagnostic!("[[: {message}");
        Flow::Continue(2)
    }
    if matches!(expr, Not(_) | And(_) | Or(_)) && crate::stack_budget_exceeded() {
        diagnostic!("conditional expression nested too deeply");
        return Err(Flow::Unwind(1));
    }
    if !session.xtrace {
        match expr {
            Word(w) => {
                if let Some(v) = w.stored_parameter(session) {
                    return Ok(!v.is_empty());
                }
            }
            Unary(pair) if matches!(pair.0, "-n" | "-z") => {
                if let Some(v) = pair.1.stored_parameter(session) {
                    return Ok(v.is_empty() == (pair.0 == "-z"));
                }
            }
            Binary(triple)
                if matches!(triple.1, "<" | ">" | "=" | "==" | "!=")
                    && (!session.shopt.nocasematch || matches!(triple.1, "<" | ">"))
                    && let Some(v) = triple.0.stored_parameter(session) =>
            {
                let op = triple.1;
                let right = &triple.2;
                if let Some(right) = right.as_literal() {
                    if matches!(op, "<" | ">") {
                        let order = pattern::text_order(v, right, session);
                        return Ok(if op == "<" {
                            order.is_lt()
                        } else {
                            order.is_gt()
                        });
                    }
                    return builtins::binary(v, op, right).map_err(error);
                }
                if matches!(op, "=" | "==" | "!=")
                    && let Some(right) = right.stored_quoted_parameter(session)
                {
                    return Ok((v == right) != (op == "!="));
                }
            }
            _ => {}
        }
    }
    match expr {
        Not(e) => match condition(e, session, status) {
            Ok(value) => Ok(!value),
            Err(Flow::Continue(code)) => Ok(code != 0),
            other => other,
        },
        And(terms) => {
            for term in terms {
                if !condition(term, session, status)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        Or(terms) => {
            let Some((last, prefix)) = terms.split_last() else {
                return Ok(false);
            };
            for term in prefix {
                match condition(term, session, status) {
                    Ok(false) | Err(Flow::Continue(1..)) => {}
                    other => return other,
                }
            }
            condition(last, session, status)
        }
        Word(word) => {
            let value = operand(session, word, status)?;
            trace(session, *status, &["-n", &value]);
            Ok(!value.is_empty())
        }
        Unary(pair) => {
            let (op, word) = (pair.0, &pair.1);
            let value = operand(session, word, status)?;
            trace(session, *status, &[op, &value]);
            if op == "-v" {
                let _status = crate::ScopedCell::enter(&arithmetic::DATA_STATUS, *status);
                // A variable holding the entire reference supplies its key expression.
                // A key interpolated into a syntactic subscript already has its value.
                if word.single_parameter().is_some()
                    && let Some((name, expr)) = crate::session::array::subscript(&value)
                    && session.is_associative(name)
                    && let Some(key_name) = crate::arithmetic::single_data_parameter(expr)
                {
                    return Ok(session.get(key_name).is_some_and(|key| {
                        !key.is_empty() && session.assoc_value(name, &key).is_some()
                    }));
                }
                return builtins::variable_set(session, &value, word.as_literal().is_none())
                    .map_err(|e| e.report("[[", session));
            }
            builtins::unary(op, &value, session).map_err(|e| e.report("[[", session))
        }
        StaticGlob(glob) => {
            let source = glob.pattern.as_ref();
            let negated = glob.op == GlobOp::Ne;
            if !session.xtrace
                && let Some(value) = glob.left.stored_parameter(session)
            {
                return Ok(glob.matches(value, source, session) != negated);
            }
            let left = operand(session, &glob.left, status)?;
            trace(session, *status, &[&left, glob.op.as_str(), source]);
            let matched = glob.matches(&left, source, session);
            Ok(matched != negated)
        }
        StaticRegex(triple) => {
            let (left, quoted, plain) = (&triple.0, &triple.1, &triple.2);
            let pattern = if session.shopt.compat <= 31 {
                plain.as_ref().unwrap_or(quoted)
            } else {
                quoted
            };
            if !session.xtrace && left.stored_parameter(session).is_some() {
                return regex_search(session, pattern.as_str().into(), |compiled, session| {
                    // Compiling the expression updates only the regex cache.
                    compiled.search(left.stored_parameter(session).unwrap())
                });
            }
            let left = operand(session, left, status)?;
            regex_match(session, *status, &left, pattern.as_str().into())
        }
        Binary(triple) => {
            let (left, op, right) = (&triple.0, triple.1, &triple.2);
            let left = operand(session, left, status)?;
            match op {
                "=" | "==" | "!=" => {
                    if !session.xtrace
                        && !session.shopt.nocasematch
                        && let Some(value) = right.stored_quoted_parameter(session)
                    {
                        return Ok((left == value) != (op == "!="));
                    }
                    if !session.shopt.nocasematch
                        && let Some(text) = right.as_literal()
                    {
                        trace(session, *status, &[&left, op, text]);
                        return Ok((left == text) != (op == "!="));
                    }
                    let captured = std::cell::Cell::new(None);
                    let mut env = crate::expansion::Expansion::new(session, *status, &captured);
                    let mut right = right.clone();
                    right.resolve(&mut env).map_err(|e| {
                        e.report("");
                        e.flow(env.session)
                    })?;
                    // Like the subject, a list joins with a space.
                    right.join_lists_with_space();
                    let right = right.extended_pattern(
                        &|name| env.lookup(name),
                        env.session.positional.as_slice(),
                    );
                    *status = env.status();
                    trace(env.session, *status, &[&left, op, &right]);
                    let matched =
                        pattern::extended::session_match(&left, &right, true, env.session);
                    Ok(matched != (op == "!="))
                }
                "=~" => {
                    let captured = std::cell::Cell::new(None);
                    let expression = if session.shopt.compat <= 31 {
                        operand(session, right, status)?
                    } else {
                        let mut env = crate::expansion::Expansion::new(session, *status, &captured);
                        let expression = env.regex(right.clone()).map_err(|e| {
                            e.report("");
                            e.flow(env.session)
                        })?;
                        *status = env.status();
                        expression.into()
                    };
                    regex_match(session, *status, &left, expression)
                }
                "-eq" | "-ne" | "-lt" | "-le" | "-gt" | "-ge" => {
                    let right = operand(session, right, status)?;
                    trace(session, *status, &[&left, op, &right]);
                    let mut number = |source: &str| {
                        arithmetic::conditional_operand(source, session, *status).map_err(|e| {
                            e.report("[[: ");
                            e.flow(session)
                        })
                    };
                    let a = number(&left)?;
                    let b = number(&right)?;
                    Ok(match op {
                        "-eq" => a == b,
                        "-ne" => a != b,
                        "-lt" => a < b,
                        "-le" => a <= b,
                        "-gt" => a > b,
                        _ => a >= b,
                    })
                }
                "<" | ">" => {
                    let right = operand(session, right, status)?;
                    trace(session, *status, &[&left, op, &right]);
                    let order = pattern::text_order(&left, &right, session);
                    Ok(if op == "<" {
                        order.is_lt()
                    } else {
                        order.is_gt()
                    })
                }
                _ => {
                    let right = operand(session, right, status)?;
                    trace(session, *status, &[&left, op, &right]);
                    builtins::binary(&left, op, &right).map_err(error)
                }
            }
        }
    }
}

fn regex_match(
    session: &mut Session,
    status: u8,
    left: &str,
    expression: std::borrow::Cow<'_, str>,
) -> Result<bool, Flow> {
    trace(session, status, &[left, "=~", &expression]);
    regex_search(session, expression, |compiled, _| compiled.search(left))
}

fn regex_search(
    session: &mut Session,
    expression: std::borrow::Cow<'_, str>,
    search: impl FnOnce(&Compiled, &Session) -> Result<Option<Vec<String>>, ()>,
) -> Result<bool, Flow> {
    let locale = pattern::session_locale(session);
    let _guard = locale.as_ref().and_then(|l| l.enter());
    let ignore_case = session.shopt.nocasematch;
    let bank = usize::from(ignore_case);
    let recent = &mut session.regex[bank];
    let uncached;
    let hit = recent.iter().rposition(|r| {
        r.pattern == expression
            && r.locale.as_ref().map(std::rc::Rc::as_ptr)
                == locale.as_ref().map(std::rc::Rc::as_ptr)
    });
    if let Some(index) = hit {
        if index + 1 < recent.len() {
            recent[index..].rotate_left(1);
        }
        uncached = None;
    } else {
        let compiled = Compiled::new(expression.into_owned(), ignore_case, locale)
            .map_err(|()| Flow::Continue(2))?;
        if compiled.regex.is_err() || compiled.pattern.len() > 4096 {
            uncached = Some(compiled);
        } else {
            // Native compiled expressions can occupy many times their source size.
            if compiled.pattern.len() > 512 {
                recent.retain(|entry| entry.pattern.len() <= 512);
            }
            if recent.len() == 64 {
                recent.remove(0);
            }
            recent.push(std::rc::Rc::new(compiled));
            uncached = None;
        }
    }
    let compiled = uncached
        .as_ref()
        .unwrap_or_else(|| session.regex[bank].last().unwrap());
    let result = search(compiled, session).map_err(|()| Flow::Continue(2))?;
    let matched = result.is_some();
    session.replace_array("BASH_REMATCH", result.unwrap_or_default());
    Ok(matched)
}

// Return the end of a POSIX ERE list, measured from just after its opening '['.
fn ere_list_end(body: &[u8]) -> Option<usize> {
    let mut i = usize::from(body.first() == Some(&b'^'));
    i += usize::from(body.get(i) == Some(&b']'));
    while let Some(&byte) = body.get(i) {
        if byte == b']' {
            return Some(i);
        }
        if byte == b'['
            && let Some((length, _)) = pattern::posix_list_item(&body[i..])
        {
            i += length;
        } else {
            i += 1;
        }
    }
    None
}

fn open_list(pattern: &str) -> Option<usize> {
    let bytes = pattern.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'[' => match ere_list_end(&bytes[i + 1..]) {
                Some(n) => i += n + 2,
                None => return Some(i),
            },
            _ => i += 1,
        }
    }
    None
}

pub(crate) fn quote_regex(buffer: &mut String, scan_from: &mut usize, mut text: &str) {
    let before = buffer.len();
    let mut pending_escape = None;
    if let Some(at) = open_list(&buffer[*scan_from..]) {
        let start = *scan_from + at;
        *scan_from = start;
        buffer.push_str(text);
        let Some(close) = ere_list_end(&buffer.as_bytes()[start + 1..]) else {
            return;
        };
        let end = start + close + 2;
        buffer.truncate(end);
        text = &text[end - before..];
    } else if buffer
        .as_bytes()
        .iter()
        .rev()
        .take_while(|&&b| b == b'\\')
        .count()
        % 2
        != 0
    {
        // A raw trailing escape can change whether the next quoted byte
        // opens a bracket list. Revisit just that delimiter next time.
        pending_escape = before.checked_sub(1);
    }
    for c in text.chars() {
        if "\\.[]{}()*+?^$|".contains(c) {
            buffer.push('\\');
        }
        buffer.push(c);
    }
    *scan_from = pending_escape.unwrap_or(buffer.len());
}

// Some POSIX regex implementations reject even the single-character
// collating elements in the portable character set. Preserve native
// equivalence classes whenever the host can compile the original expression.
fn portable_ere(pattern: &str) -> Option<String> {
    let bytes = pattern.as_bytes();
    let mut out = String::new();
    let mut copied = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] != b'[' {
            i += 1;
            continue;
        }
        let end = i + 1 + ere_list_end(&bytes[i + 1..])?;
        let body = &pattern[i + 1..end];
        if body.contains("[.") || body.contains("[=") {
            let list = portable_list(body)?;
            out.push_str(&pattern[copied..i]);
            out.push_str(&list);
            copied = end + 1;
        }
        i = end + 1;
    }
    if copied == 0 {
        return None;
    }
    out.push_str(&pattern[copied..]);
    Some(out)
}

fn portable_list(body: &str) -> Option<String> {
    #[derive(Clone, Copy)]
    enum Member<'a> {
        Scalar(char),
        Dash,
        Class(&'a str),
    }
    use Member::*;
    let (negative, mut rest) = body.strip_prefix('^').map_or((false, body), |s| (true, s));
    if !negative
        && let Some((n, mark)) = pattern::posix_list_item(rest.as_bytes())
        && n == rest.len()
        && matches!(mark, b'.' | b'=')
    {
        let name = &rest[2..n - 2];
        let mut chars = name.chars();
        let c = match (chars.next(), chars.next()) {
            (Some(c), None) => c,
            _ if mark == b'.' => char::from(crate::pattern::portable_symbol(name.as_bytes())?),
            _ => return None,
        };
        if c == '\0' {
            return None;
        }
        let mut quoted = String::new();
        if "\\.[]{}()*+?^$|".contains(c) {
            quoted.push('\\');
        }
        quoted.push(c);
        return Some(quoted);
    }
    let mut members = Vec::new();
    while !rest.is_empty() {
        if let Some((n, mark)) = pattern::posix_list_item(rest.as_bytes()) {
            let name = &rest[2..n - 2];
            let item = if mark == b':' {
                Class(&rest[..n])
            } else {
                let c = if name.chars().count() == 1 {
                    name.chars().next()?
                } else if mark == b'.' {
                    char::from(crate::pattern::portable_symbol(name.as_bytes())?)
                } else {
                    return None;
                };
                if c == '\0' {
                    return None;
                }
                Scalar(c)
            };
            members.push(item);
            rest = &rest[n..];
        } else {
            let c = rest.chars().next()?;
            members.push(if c == '-' { Dash } else { Scalar(c) });
            rest = &rest[c.len_utf8()..];
        }
    }
    let mut ordinary = String::new();
    let mut punctuation = [false; 4];
    fn literal(c: char, ordinary: &mut String, punctuation: &mut [bool; 4]) {
        match c {
            ']' => punctuation[0] = true,
            '^' => punctuation[1] = true,
            '[' => punctuation[2] = true,
            '-' => punctuation[3] = true,
            c => ordinary.push(c),
        }
    }
    let mut input = members.as_slice();
    while let [first, tail @ ..] = input {
        if let (Scalar(a), [Dash, Scalar(b), tail @ ..]) = (*first, tail) {
            if a > *b {
                return None;
            }
            if a.is_ascii() && b.is_ascii() {
                for byte in (a as u8)..=(*b as u8) {
                    literal(char::from(byte), &mut ordinary, &mut punctuation);
                }
            } else {
                if matches!(a, ']' | '[' | '^' | '-') || matches!(b, ']' | '[' | '^' | '-') {
                    return None;
                }
                ordinary.push(a);
                ordinary.push('-');
                ordinary.push(*b);
            }
            input = tail;
        } else {
            match *first {
                Scalar(c) => literal(c, &mut ordinary, &mut punctuation),
                Dash if tail.is_empty() || input.len() == members.len() => punctuation[3] = true,
                Dash => return None,
                Class(s) => ordinary.push_str(s),
            }
            input = tail;
        }
    }
    let [closing, caret, opening, dash] = punctuation;
    if !negative && caret && !closing && ordinary.is_empty() && !opening && !dash {
        return Some(r"\^".into());
    }
    let mut result = String::from(if negative { "[^" } else { "[" });
    if closing {
        result.push(']');
    }
    result.push_str(&ordinary);
    if opening {
        result.push('[');
    }
    let dash_first = !negative && caret && !opening && !closing && ordinary.is_empty();
    if dash && dash_first {
        result.push('-');
    }
    if caret {
        result.push('^');
    }
    if dash && !dash_first {
        result.push('-');
    }
    result.push(']');
    Some(result)
}

pub struct Compiled {
    locale: Option<std::rc::Rc<pattern::PatternLocale>>,
    pattern: String,
    regex: Result<Box<libc::regex_t>, String>,
    captures: usize,
    suffix_len: usize,
    stack_reserve: usize,
}

impl Compiled {
    fn new(
        pattern: String,
        ignore_case: bool,
        locale: Option<std::rc::Rc<pattern::PatternLocale>>,
    ) -> Result<Self, ()> {
        let (groups, branches) = regex_shape(&pattern);
        // Native regex libraries can traverse a tree recursively. Shell call
        // depth can change between compilation and a later cached match.
        let stack_reserve = groups.saturating_add(branches).saturating_mul(256);
        regex_stack_available(stack_reserve)?;
        let encoded = CString::new(pattern.as_str()).map_err(|_| ())?;
        let mut regex = Box::<libc::regex_t>::new_uninit();
        let flags = if ignore_case {
            libc::REG_EXTENDED | libc::REG_ICASE
        } else {
            libc::REG_EXTENDED
        };
        let compile = |compiled: *mut libc::regex_t, bytes: &CString| unsafe {
            libc::regcomp(compiled, bytes.as_ptr(), flags)
        };
        let code = compile(regex.as_mut_ptr(), &encoded);
        if code != 0
            && portable_ere(&pattern)
                .and_then(|p| CString::new(p).ok())
                .is_none_or(|p| compile(regex.as_mut_ptr(), &p) != 0)
        {
            return Ok(Self {
                pattern,
                locale,
                regex: Err({
                    let mut buffer = [0; 256];
                    unsafe {
                        libc::regerror(code, std::ptr::null(), buffer.as_mut_ptr(), buffer.len());
                        std::ffi::CStr::from_ptr(buffer.as_ptr())
                            .to_string_lossy()
                            .into_owned()
                    }
                }),
                captures: 0,
                stack_reserve,
                suffix_len: 0,
            });
        }
        let captures = groups + 1;
        let suffix_len = if ignore_case {
            0
        } else {
            required_suffix(&pattern)
        };
        Ok(Self {
            pattern,
            locale,
            regex: Ok(unsafe { regex.assume_init() }),
            captures,
            stack_reserve,
            suffix_len,
        })
    }

    fn search(&self, text: &str) -> Result<Option<Vec<String>>, ()> {
        let regex = self.regex.as_deref().map_err(|reason| {
            diagnostic!(
                "[[: invalid regular expression `{}': {reason}",
                self.pattern
            );
        })?;
        if self.suffix_len != 0 {
            let end = self.pattern.len() - 1;
            if !text.ends_with(&self.pattern[end - self.suffix_len..end]) {
                // Keep the native C-string input contract even on early misses.
                return if memchr::memchr(0, text.as_bytes()).is_some() {
                    Err(())
                } else {
                    Ok(None)
                };
            }
        }
        let mut small_text = [0u8; 256];
        let allocated;
        let encoded = if text.len() < small_text.len() {
            small_text[..text.len()].copy_from_slice(text.as_bytes());
            std::ffi::CStr::from_bytes_with_nul(&small_text[..=text.len()]).map_err(|_| ())?
        } else {
            allocated = CString::new(text).map_err(|_| ())?;
            allocated.as_c_str()
        };
        let empty = libc::regmatch_t {
            rm_so: -1,
            rm_eo: -1,
        };
        let mut small_matches = [empty; 16];
        let mut large_matches;
        let matched = if self.captures <= small_matches.len() {
            &mut small_matches[..self.captures]
        } else {
            large_matches = vec![empty; self.captures];
            &mut large_matches[..]
        };
        regex_stack_available(self.stack_reserve)?;
        match unsafe {
            libc::regexec(
                regex,
                encoded.as_ptr(),
                matched.len(),
                matched.as_mut_ptr(),
                0,
            )
        } {
            0 => Ok(Some(
                matched
                    .iter()
                    .map(|m| {
                        text.get(m.rm_so as usize..m.rm_eo as usize)
                            .unwrap_or_default()
                            .to_owned()
                    })
                    .collect(),
            )),
            libc::REG_NOMATCH => Ok(None),
            _ => Err(()),
        }
    }
}

// These EREs contain only concatenation, single-atom quantifiers and anchors.
// Every valid match must end with the final run of literal ASCII characters.
// More expressive syntax and case folding continue through the POSIX engine.
fn required_suffix(pattern: &str) -> usize {
    let Some(body) = pattern.strip_suffix('$') else {
        return 0;
    };
    if !body
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || b"_. /-^$+?*".contains(&c))
    {
        return 0;
    }
    body.bytes()
        .rev()
        .take_while(u8::is_ascii_alphanumeric)
        .count()
}

impl Drop for Compiled {
    fn drop(&mut self) {
        if let Ok(regex) = self.regex.as_deref_mut() {
            unsafe { libc::regfree(regex) };
        }
    }
}

// libc exposes regex_t as opaque on our targets. Count ERE capture groups
// so trailing unmatched groups are still published as empty Bash array elements.
fn regex_stack_available(reserve: usize) -> Result<(), ()> {
    if reserve > 4096 {
        let marker = 0u8;
        if crate::stack_budget_exceeded_at(
            std::ptr::from_ref(&marker).addr().saturating_sub(reserve),
        ) {
            diagnostic!("[[: regular expression exceeds available stack");
            return Err(());
        }
    }
    Ok(())
}

fn regex_shape(expression: &str) -> (usize, usize) {
    let mut bytes = expression.as_bytes();
    let mut groups = 0;
    let mut branches = 0;
    while let Some((&byte, rest)) = bytes.split_first() {
        bytes = rest;
        match byte {
            b'\\' => bytes = bytes.get(1..).unwrap_or_default(),
            b'(' => groups += 1,
            b'|' | b'+' | b'*' | b'?' | b'{' => branches += 1,
            b'[' => {
                bytes = ere_list_end(bytes).map_or(&[][..], |end| &bytes[end + 1..]);
            }
            _ => {}
        }
    }
    (groups, branches)
}

#[cfg(test)]
#[test]
fn portable_ere_accepts_bracket_operands() {
    for (source, literal) in [
        ("[[.[.]]", r"\["),
        ("[[.].]]", r"\]"),
        ("[[=[=]]", r"\["),
        ("[[=]=]]", r"\]"),
    ] {
        assert_eq!(portable_ere(source).as_deref(), Some(literal));
    }
}
