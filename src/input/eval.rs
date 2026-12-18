use std::rc::Rc;

use crate::parser::{self, Statement};
use crate::{Flow, Session};

pub(crate) fn builtin(
    session: &mut Session,
    args: &[String],
    status: u8,
    posix_special: bool,
) -> Flow {
    let args = match args.split_first() {
        Some((opt, rest)) if opt == "--" => rest,
        Some((opt, _)) if opt == "--help" => {
            crate::builtins::control::help(&[String::from("eval")], session.shopt.glob.extglob);
            return Flow::Continue(2);
        }
        Some((opt, _)) if opt.starts_with('-') && opt.len() > 1 => {
            let flag = opt[1..].chars().next().unwrap();
            diagnostic!("eval: -{flag}: invalid option\neval: usage: eval [arg ...]");
            return if !session.interactive && posix_special && session.tested_depth == 0 {
                Flow::Exit(2)
            } else {
                Flow::Continue(2)
            };
        }
        _ => args,
    };
    if crate::stack_budget_exceeded() {
        diagnostic!("eval: nesting limit exceeded");
        return Flow::Unwind(1);
    }
    let joined;
    let source = match args {
        [] => return Flow::Continue(0),
        [one] => one.as_str(),
        many => {
            joined = many.join(" ");
            &joined
        }
    };
    if !session.xtrace
        && !session.verbose
        && !session.traps.observes_commands()
        && !session.traps.debug_handler()
        && !session.reads_aliases()
        && let Some((lhs, val)) = plain_eval_assignment(source)
    {
        let done = if !lhs.ends_with('+')
            && let Some((base, sub)) = crate::session::array::subscript(lhs)
        {
            crate::Session::plain_decimal(sub)
                .filter(|&index| index >= 0)
                .is_some_and(|index| session.assign_existing_indexed(base, index, val.into()))
        } else {
            session.assign_existing_literal(lhs, val)
                || session.assign_new_plain_literal(lhs.strip_suffix('+').unwrap_or(lhs), val)
        };
        if done {
            return Flow::Continue(0);
        }
    }
    // Bash 5.3 uses the calling line even when a quoted argument spans lines.
    let line = session
        .current_command
        .as_ref()
        .map_or(1, |location| location.line());
    let previous = std::mem::replace(&mut session.evaluating, true);
    session.trace_depth += 1;
    let flow = super::text(session, source, status, false, false, Some(line));
    session.trace_depth -= 1;
    session.evaluating = previous;
    flow
}

fn plain_eval_assignment(source: &str) -> Option<(&str, &str)> {
    let command = source.strip_suffix('\n').unwrap_or(source);
    let (lhs, raw) = command.split_once('=')?;
    let valid_lhs = parser::is_identifier(lhs.strip_suffix('+').unwrap_or(lhs))
        || (!lhs.ends_with('+')
            && crate::session::array::subscript(lhs)
                .is_some_and(|(base, sub)| parser::is_identifier(base) && !sub.is_empty()));
    if !valid_lhs {
        return None;
    }
    if raw.bytes().all(parser::plain_byte) {
        return Some((lhs, raw));
    }
    if let Some(quoted) = raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\''))
        && !quoted.contains(['\'', '\n', '\0'])
    {
        return Some((lhs, quoted));
    }
    None
}

#[derive(Clone, Default)]
pub(crate) struct EvalCache {
    seen: Vec<Rc<str>>,
    parsed: Vec<Rc<Entry>>,
    trap_lines: Option<Rc<TrapLines>>,
}

// Keep the eval working-set limit across all registered traps. An action
// executing recursively owns its reader until it returns to this list.
#[derive(Default, Clone)]
pub(crate) struct TrapPrograms(Vec<(i32, EvalCache)>);

impl TrapPrograms {
    fn take(&mut self, sig: i32) -> EvalCache {
        self.0
            .iter()
            .rposition(|(owner, _)| *owner == sig)
            .map(|i| self.0.remove(i).1)
            .unwrap_or_default()
    }

    pub(crate) fn forget(&mut self, sig: i32) {
        self.0.retain(|(owner, _)| *owner != sig);
    }

    fn put(&mut self, sig: i32, cache: EvalCache) {
        self.forget(sig);
        let weight =
            |c: &EvalCache| c.seen.len().max(c.parsed.len()) + usize::from(c.trap_lines.is_some());
        if weight(&cache) == 0 {
            return;
        }
        let mut used = weight(&cache);
        if let Some(last) = self.0.iter().rposition(|(_, other)| {
            used += weight(other);
            used > 16
        }) {
            self.0.drain(..=last);
        }
        self.0.push((sig, cache));
    }
}

pub(super) struct Entry {
    source: Rc<str>,
    program: Vec<Statement>,
    line: usize,
    eof: bool,
    options: parser::ReadOptions,
}

pub(super) enum Program {
    Fresh(Vec<Statement>),
    Cached(Rc<Entry>),
}

impl AsRef<[Statement]> for Program {
    fn as_ref(&self) -> &[Statement] {
        match self {
            Self::Fresh(statements) => statements,
            Self::Cached(entry) => &entry.program,
        }
    }
}

impl Program {
    pub(super) fn run(self, session: &mut Session, status: u8, tail: bool) -> Flow {
        match self {
            Self::Fresh(statements) => crate::execute_program(session, statements, status, tail),
            Self::Cached(entry) => {
                crate::eval::borrowed_program(session, &entry.program, status, tail)
            }
        }
    }
}

fn remember<T>(entries: &mut Vec<T>, value: T) {
    const CAPACITY: usize = 16;
    if entries.len() == CAPACITY {
        entries.remove(0);
    }
    entries.push(value);
}

pub(super) fn parse(
    session: &mut Session,
    source: &str,
    eof: bool,
    line: usize,
) -> Result<Program, parser::Error> {
    // Keep a bounded working set and promote only repeated source. A multiline function
    // or generated conditional can exceed a page without being a large script.
    const MAX_CACHED_SOURCE: usize = 16 * 1024;
    if source.len() > MAX_CACHED_SOURCE {
        return parser::session_source_at(source, eof, session, line).map(Program::Fresh);
    }
    if let Some(statement) = parser::literal_assignment(source, line) {
        return Ok(Program::Fresh(vec![statement]));
    }
    // Alias replacement can rewrite source locations and emit parse-time
    // diagnostics. An unfinished here-document can warn every time it is read.
    // A here-document needs two '<' bytes, possibly separated by a line continuation.
    if session.reads_aliases()
        || source
            .split_once('<')
            .is_some_and(|(_, rest)| rest.contains('<'))
    {
        return parser::session_source_at(source, eof, session, line).map(Program::Fresh);
    }
    if let Some(program) = cached(session, source, eof, line) {
        return Ok(program);
    }
    let program = parser::session_source_at(source, eof, session, line)?;
    if let Some(statement) = program.first() {
        let options = parser::ReadOptions::from(&*session);
        let cache = &mut session.eval_cache;
        let text = statement.location.full_source();
        if cache.seen.iter().rev().any(|seen| &**seen == source) {
            let entry = Rc::new(Entry {
                source: text.clone(),
                program,
                line,
                eof,
                options,
            });
            remember(&mut cache.parsed, entry.clone());
            return Ok(Program::Cached(entry));
        } else {
            // Generated strings often change on every call. Keep the parser's
            // source allocation and only save an AST after the text recurs.
            remember(&mut cache.seen, text.clone());
        }
    }
    Ok(Program::Fresh(program))
}

fn cached(session: &mut Session, source: &str, eof: bool, line: usize) -> Option<Program> {
    let options = parser::ReadOptions::from(&*session);
    let entries = &mut session.eval_cache.parsed;
    let index = entries.iter().rposition(|entry| {
        entry.line == line
            && entry.eof == eof
            && entry.options == options
            && &*entry.source == source
    })?;
    // Move the accessed entry to the newest end of this bounded store.
    // The usual repeated-eval hit is already the last entry.
    if index + 1 != entries.len() {
        entries[index..].rotate_left(1);
    }
    Some(Program::Cached(entries.last().unwrap().clone()))
}

struct TrapLines {
    source: Rc<str>,
    options: parser::ReadOptions,
    lines: Vec<(usize, Vec<Statement>)>,
}

impl TrapLines {
    fn prepare(session: &mut Session, source: &Rc<str>) -> Option<Rc<Self>> {
        let options = parser::ReadOptions::from(&*session);
        if let Some(cached) = &session.eval_cache.trap_lines
            && cached.options == options
            && Rc::ptr_eq(&cached.source, source)
        {
            return Some(cached.clone());
        }
        // Only complete word-only physical lines can be parsed ahead without
        // suppressing a parser diagnostic or consuming a continuation. General
        // actions use the reader and its per-command cache.
        if source.len() > 16 * 1024
            || !source.bytes().all(|b| {
                b.is_ascii_alphanumeric()
                    || matches!(
                        b,
                        b' ' | b'\t'
                            | b'\n'
                            | b'_'
                            | b'='
                            | b':'
                            | b'$'
                            | b'+'
                            | b'-'
                            | b'%'
                            | b'?'
                            | b'/'
                            | b'.'
                    )
            })
        {
            return None;
        }
        let mut lines = Vec::new();
        let mut start = 0;
        for (index, line) in source.split_inclusive('\n').enumerate() {
            if line
                .split_ascii_whitespace()
                .next()
                .is_some_and(parser::reserved)
            {
                return None;
            }
            let end = start + line.len();
            let ast =
                parser::session_source_at(line, end == source.len(), session, index + 1).ok()?;
            lines.push((start, ast));
            start = end;
        }
        let prepared = Rc::new(Self {
            source: source.clone(),
            options,
            lines,
        });
        session.eval_cache.trap_lines = Some(prepared.clone());
        Some(prepared)
    }

    fn run(&self, session: &mut Session, mut status: u8) -> Flow {
        let mut ran = false;
        for (index, (start, ast)) in self.lines.iter().enumerate() {
            if index != 0
                && (!trap_cache_allowed(session)
                    || parser::ReadOptions::from(&*session) != self.options)
            {
                return super::text(
                    session,
                    &self.source[*start..],
                    status,
                    false,
                    false,
                    Some(index + 1),
                );
            }
            if !ast.is_empty() {
                ran = true;
                match crate::eval::borrowed_program(session, ast, status, false).finish_input_unit()
                {
                    Flow::Continue(code) => status = code,
                    other => return other,
                }
            }
        }
        Flow::Continue(if ran { status } else { 0 })
    }
}

fn trap_cache_allowed(session: &Session) -> bool {
    !session.verbose && !session.reads_aliases() && !session.history_enabled && !session.histexpand
}

// A previously parsed single-line trap can execute its cached program directly.
// Changes to aliases, parser options or verbose input use the normal reader.
pub(crate) fn trap_text(session: &mut Session, sig: i32, source: &Rc<str>, status: u8) -> Flow {
    let mut action = session.traps.parsed_actions.take(sig);
    std::mem::swap(&mut session.eval_cache, &mut action);
    let result = run_trap_text(session, source, status);
    std::mem::swap(&mut session.eval_cache, &mut action);
    if session.traps.owns_action(sig, source) {
        session.traps.parsed_actions.put(sig, action);
    }
    result
}

fn run_trap_text(session: &mut Session, source: &Rc<str>, status: u8) -> Flow {
    let _reader = super::enter_string_reader();
    let multiline = source.contains('\n');
    if multiline
        && trap_cache_allowed(session)
        && let Some(prepared) = TrapLines::prepare(session, source)
    {
        return prepared.run(session, status);
    }
    if !session.verbose
        && !multiline
        && !session.reads_aliases()
        && let Some(program) = cached(session, source, true, 1)
    {
        return program.run(session, status, false).finish_input_unit();
    }
    super::text(session, source, status, false, false, Some(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_used_eval_entry_survives_changing_neighbors() {
        let mut session = Session::default();
        for _ in 0..2 {
            parse(&mut session, ": repeated", true, 1).unwrap();
        }
        for i in 0..24 {
            let source = format!(": candidate{i}");
            for _ in 0..2 {
                parse(&mut session, &source, true, 1).unwrap();
            }
            assert!(cached(&mut session, ": repeated", true, 1).is_some());
        }
        assert!(cached(&mut session, ": repeated", true, 2).is_none());
    }
}
