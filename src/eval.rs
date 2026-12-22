mod select;
mod timing;

use crate::Session;
use crate::execute::{self, Flow};
use crate::parser::{CasePattern, Command, Statement};
use std::borrow::Cow;

pub fn execute_program(
    session: &mut Session,
    program: Vec<Statement>,
    status: u8,
    replace_last: bool,
) -> Flow {
    run_statements(
        session,
        program.into_iter().map(Cow::Owned),
        status,
        replace_last,
        &mut [],
    )
}

fn run_statements<'a>(
    session: &mut Session,
    iter: impl Iterator<Item = Cow<'a, Statement>>,
    mut status: u8,
    replace_last: bool,
    literals: &mut [Option<Box<execute::PreparedCommand>>],
) -> Flow {
    if crate::stack::needs_segment() {
        return crate::stack::on_segment(|| {
            run_statements(session, iter, status, replace_last, literals)
        });
    }
    let mut literals = literals.iter_mut();
    let mut statements = iter.peekable();
    while let Some(statement) = statements.next() {
        if session.noexec {
            return Flow::Continue(0);
        }
        if session.interactive
            && session.jobs.notify
            && session.jobs.controlling()
            && !session.jobs.is_empty()
            && session.traps.notification_pending()
        {
            session.jobs.poll();
            session.jobs.report_changes(session.posix);
        } else if session.interactive && session.jobs.controlling() {
            // Keep names of unreported jobs until the next visible prompt.
            session.jobs.poll_changes(&mut session.traps);
        } else {
            session
                .jobs
                .reap_jobs(&mut session.traps, session.last_background);
        }
        session.refresh_referenced_globignore();
        if !session.shopt.globasciiranges {
            crate::pattern::sync_ranges(session);
        }
        let literal = literals.next().and_then(Option::as_deref_mut);
        if session.interactive && session.completions.in_callback() {
            crate::editor::preview::statement();
        }
        if !session.coprocesses.is_empty() {
            crate::execute::coprocess::refresh(session);
        }
        if session.traps.active() {
            match crate::traps::dispatch(session, status) {
                Flow::Continue(_) => {}
                flow => return flow,
            }
        }
        if !statement.condition.allows(status) {
            continue;
        }
        session.assigned_lineno = None;
        let _action_aliases = if session.traps.in_action() {
            if session
                .traps
                .in_action_child(session.function_depth + session.source_depth)
                || session.signal_line.is_some() && !session.traps.in_nested_action()
            {
                session.signal_line = Some(statement.location.line());
            }
            Some(statement.location.enter_trap_statement())
        } else {
            session.current_command = Some(statement.location.clone());
            None
        };
        let negated = statement.negated;
        let tested = negated
            || statements
                .peek()
                .is_some_and(|s| s.condition != crate::parser::Condition::Always);
        session.tested_depth += u32::from(tested);
        // Compound lists test each command in their body. A failed condition
        // such as { false && :; } must not fire ERR again at the closing brace.
        let reports_failure = reports_failure(&statement.command);
        // Bash decides whether ERR applies before executing the simple command.
        // A function can install the first handler while that command runs.
        let error_trapped =
            reports_failure && !tested && !session.tested_eval && session.traps.error_handler();
        let flow = if let Some(flow) =
            literal.and_then(|cmd| cmd.run_literal(&statement, session, status))
        {
            single_status(session, &flow);
            flow
        } else {
            dispatch(
                session,
                match statement {
                    Cow::Owned(stmt) => Cow::Owned(stmt.command),
                    Cow::Borrowed(stmt) => Cow::Borrowed(&stmt.command),
                },
                status,
                replace_last
                    && statements.peek().is_none()
                    && !negated
                    && session.traps.can_replace_shell(),
            )
        };
        session.tested_depth -= u32::from(tested);
        if session.traps.active()
            && crate::traps::terminating_signal().is_some()
            && !matches!(flow, Flow::Exit(_))
        {
            // The interrupted write never completed. EXIT sees the status
            // that was current before the producer's command began.
            return Flow::Exit(status);
        }
        if std::mem::take(&mut session.jobs.foreground_interrupted)
            && let Some(flow) = interrupted_job(session)
        {
            return flow;
        }
        match flow {
            Flow::CompoundRedirect(code) => {
                status = if negated { u8::from(code == 0) } else { code }
            }
            Flow::Discard(code)
                if session.exit_on_error() && !tested && session.tested_depth == 0 =>
            {
                return Flow::Exit(code);
            }
            Flow::Continue(code) => {
                if code != 0 && reports_failure && !tested && session.tested_depth == 0 {
                    if error_trapped {
                        let flow = crate::traps::error(session, code);
                        if !matches!(flow, Flow::Continue(_)) {
                            return flow;
                        }
                    }
                    if session.exit_on_error() {
                        return Flow::Exit(code);
                    }
                }
                status = if negated { u8::from(code == 0) } else { code };
            }
            other => return other,
        }
    }
    if session.traps.active() {
        crate::traps::dispatch(session, status)
    } else {
        Flow::Continue(status)
    }
}

fn reports_failure(command: &Command) -> bool {
    match command {
        Command::Pipeline(stages) => {
            stages.len() != 1
                || matches!(
                    stages[0].compound.as_deref(),
                    None | Some(Command::Subshell(_))
                )
        }
        Command::Simple(_)
        | Command::LiteralAssignment(..)
        | Command::Scalar(_)
        | Command::ArrayAssignment(..)
        | Command::Subshell(_)
        | Command::Function(_)
        | Command::Test(_)
        | Command::Arithmetic(_) => true,
        _ => false,
    }
}

fn timed(session: &mut Session, command: Cow<'_, Command>, status: u8, posix: bool) -> Flow {
    let report_error = reports_failure(&command) && session.tested_depth == 0;
    let has_handler = report_error && session.traps.error_handler();
    let timer = timing::Timer::start();
    let mut flow = dispatch(session, command, status, false);
    if report_error
        && let Flow::Continue(code) = flow
        && code != 0
    {
        if has_handler {
            flow = crate::traps::error(session, code);
        }
        if session.exit_on_error() && matches!(flow, Flow::Continue(_)) {
            flow = Flow::Exit(code);
        }
    }
    // A trap triggered by the timed command runs before its report, as in Bash.
    if let Flow::Continue(code) = flow
        && session.traps.active()
    {
        flow = crate::traps::dispatch(session, code);
    }
    if !matches!(flow, Flow::Return(_)) {
        timer.report(session, posix);
    }
    flow
}

pub(crate) fn borrowed_program(
    session: &mut Session,
    body: &[Statement],
    status: u8,
    tail: bool,
) -> Flow {
    run_statements(
        session,
        body.iter().map(Cow::Borrowed),
        status,
        tail,
        &mut [],
    )
}

pub(crate) fn command(session: &mut Session, command: Command, status: u8, tail: bool) -> Flow {
    dispatch(session, Cow::Owned(command), status, tail)
}

pub(crate) fn compound(
    session: &mut Session,
    command: std::rc::Rc<Command>,
    status: u8,
    stage: bool,
) -> Flow {
    if stage && let Command::Subshell(body) = command.as_ref() {
        return crate::subshell::explicit_body(session, body, status);
    }
    match std::rc::Rc::try_unwrap(command) {
        Ok(owned) => dispatch(session, Cow::Owned(owned), status, false),
        Err(shared) => dispatch(session, Cow::Borrowed(shared.as_ref()), status, false),
    }
}

fn dispatch(session: &mut Session, command: Cow<'_, Command>, status: u8, tail: bool) -> Flow {
    // A pipeline stage may hold a redirected compound. Check before entering
    // its redirection frame, including when the body will run in a child.
    let recursive = match command.as_ref() {
        Command::Pipeline(stages) => stages.len() != 1 || stages[0].compound.is_some(),
        Command::Simple(_)
        | Command::LiteralAssignment(..)
        | Command::Scalar(_)
        | Command::ArrayAssignment(..)
        | Command::Arithmetic(_)
        | Command::Test(_)
        | Command::Function(_) => false,
        _ => true,
    };
    if recursive && crate::stack_budget_exceeded() {
        diagnostic!("command nesting limit exceeded");
        return Flow::Unwind(1);
    }
    if matches!(command.as_ref(), Command::Arithmetic(_) | Command::Test(_))
        && let Some(flow) = crate::traps::debug(session, status)
    {
        return flow;
    }
    let scope = session.substitutions.scope();
    let outer_scope = std::mem::replace(&mut session.substitutions.current_scope, scope);
    let single = match command.as_ref() {
        // A redirected group, loop or conditional is stored as one stage. Its
        // body has already recorded the statuses of the last pipeline it ran.
        Command::Pipeline(stages) => {
            stages.len() == 1
                && stages[0].compound.as_deref().is_none_or(|compound| {
                    matches!(
                        compound,
                        Command::Subshell(_) | Command::Test(_) | Command::Arithmetic(_)
                    )
                })
        }
        Command::Simple(_)
        | Command::LiteralAssignment(..)
        | Command::Scalar(_)
        | Command::ArrayAssignment(..)
        | Command::Subshell(_)
        | Command::Test(_)
        | Command::Arithmetic(_) => true,
        _ => false,
    };
    // Bash marks final simple commands for implicit exec, including the last
    // arm of an AND/OR list, but keeps a shell for compound command bodies.
    let tail = tail
        && !matches!(
            command.as_ref(),
            Command::Group(_) | Command::Case(_) | Command::If(_)
        );
    let fixed_lineno = matches!(
        command.as_ref(),
        Command::Test(_) | Command::Arithmetic(_) | Command::ForArithmetic(_)
    );
    let previous_fixed = std::mem::replace(&mut session.fixed_lineno, fixed_lineno);
    let result = match command {
        Cow::Borrowed(Command::LiteralAssignment(text, end)) => {
            execute::literal_assignment(session, text, end.get() as usize, status, tail)
                .unwrap_or_else(execution_error)
        }
        Cow::Borrowed(Command::Scalar(pair)) => {
            execute::run_scalar(Cow::Borrowed(pair.as_ref()), status, tail, session)
                .unwrap_or_else(execution_error)
        }
        Cow::Borrowed(Command::ArrayAssignment(name_len, pair)) => {
            execute::run_array_assignment(*name_len, Cow::Borrowed(pair.as_ref()), status, session)
                .unwrap_or_else(execution_error)
        }
        Cow::Borrowed(Command::Simple(words)) => {
            execute::run_simple_words(words, status, tail, session).unwrap_or_else(execution_error)
        }
        Cow::Borrowed(Command::Pipeline(stages)) if stages.len() == 1 => {
            execute::run_single(Cow::Borrowed(&stages[0]), status, tail, session)
                .unwrap_or_else(execution_error)
        }
        Cow::Borrowed(Command::Timed { posix, command }) => {
            timed(session, Cow::Borrowed(command), status, *posix)
        }
        Cow::Borrowed(Command::Subshell(body)) => {
            crate::subshell::launch_borrowed(session, body, status)
        }
        Cow::Borrowed(Command::If(clause)) => run_if(
            session,
            clause
                .branches
                .iter()
                .map(|(condition, body)| (condition.as_ref(), body.as_ref())),
            clause.otherwise.as_ref(),
            status,
            tail,
            borrowed_program,
        ),
        Cow::Borrowed(Command::Function(pair))
            if !(session.allexport
                || session.readonly_functions.contains(&pair.0)
                || session.posix && posix_function_error(&pair.0).is_some())
                && session.functions.get(&pair.0).is_some_and(|old| {
                    std::rc::Rc::ptr_eq(&old.definition, &pair.1)
                        && old.source.as_ref() == session.function_source()
                }) =>
        {
            Flow::Continue(0)
        }
        Cow::Borrowed(Command::While(clause)) => run_while(
            session,
            clause.until,
            &clause.condition,
            &clause.body,
            status,
        ),
        Cow::Borrowed(Command::For(c)) => run_for(
            session,
            c.select,
            &c.header,
            &c.name,
            c.words.as_deref(),
            &c.body,
            status,
        ),
        Cow::Borrowed(Command::ForArithmetic(c)) => {
            run_arithmetic_loop(session, &c.init, &c.condition, &c.step, &c.body, status)
        }
        Cow::Borrowed(Command::Case(c)) => run_case(
            session,
            &c.header,
            Cow::Borrowed(&c.word),
            &c.arms,
            status,
            tail,
        ),
        Cow::Borrowed(Command::Group(body)) => borrowed_program(session, body, status, tail),
        Cow::Borrowed(Command::Arithmetic(expr)) => {
            crate::arithmetic::command(expr, session, status, true)
        }
        Cow::Borrowed(Command::Test(expr)) => {
            crate::test_expression::evaluate(expr, session, status)
        }
        _ => run_command(session, command.into_owned(), status, tail),
    };
    session.fixed_lineno = previous_fixed;
    if single {
        single_status(session, &result);
    }
    session.substitutions.current_scope = outer_scope;
    session.substitutions.finish(scope, &mut session.traps);
    result
}

#[cold]
fn execution_error(error: std::io::Error) -> Flow {
    diagnostic!("{}", crate::builtins::os_message(&error));
    Flow::Continue(1)
}

fn single_status(session: &mut Session, flow: &Flow) {
    if let Flow::Discard(code)
    | Flow::NextInput(code)
    | Flow::Unwind(code)
    | Flow::Continue(code)
    | Flow::Exit(code)
    | Flow::Return(code) = flow
    {
        session.pipe_status.single(*code);
    }
}

fn run_if<P: AsRef<[Statement]>>(
    session: &mut Session,
    branches: impl IntoIterator<Item = (P, P)>,
    otherwise: P,
    status: u8,
    tail: bool,
    run: impl Fn(&mut Session, P, u8, bool) -> Flow,
) -> Flow {
    let mut last = status;
    for (condition, body) in branches {
        session.tested_depth += 1;
        let flow = run(session, condition, last, false);
        session.tested_depth -= 1;
        match flow {
            Flow::Continue(0) => return run(session, body, 0, tail),
            Flow::Continue(code) => last = code,
            other => return other,
        }
    }
    if otherwise.as_ref().is_empty() {
        Flow::Continue(0)
    } else {
        run(session, otherwise, last, tail)
    }
}

fn run_while(
    session: &mut Session,
    until: bool,
    condition: &[Statement],
    body: &[Statement],
    status: u8,
) -> Flow {
    let mut cache = LoopProgram::default();
    repeat(session, body, status, |s, last| {
        s.tested_depth += 1;
        let flow = cache.run(s, condition, last);
        s.tested_depth -= 1;
        match flow {
            Flow::Continue(code) => Ok(((code == 0) != until).then_some(code)),
            other => Err(other),
        }
    })
}

fn run_for(
    session: &mut Session,
    select: bool,
    header: &crate::parser::Location,
    name: &str,
    words: Option<&[crate::word::Word]>,
    body: &[Statement],
    status: u8,
) -> Flow {
    if !crate::word::is_identifier(name) {
        diagnostic!("{name}: invalid loop variable");
        return Flow::Continue(1);
    }
    let implicit_words = words.is_none();
    let quoted_args = matches!(words, Some([crate::word::Word::Expanded(parts)])
        if matches!(parts.as_slice(), [crate::word::Part::Parameter { name, quoted: true }] if name == "@"));
    let snapshot = (implicit_words || quoted_args).then(|| session.positional.snapshot());
    let literals = words.filter(|w| !select && w.iter().all(|word| word.as_literal().is_some()));
    let items = match words {
        Some(words) if snapshot.is_none() && literals.is_none() => {
            let captured = std::cell::Cell::new(None);
            let mut env = crate::expansion::Expansion::new(session, status, &captured);
            let mut fields = Vec::new();
            for word in words {
                if let Err(error) = env.append_fields(word.clone(), &mut fields) {
                    error.report("");
                    return error.flow(env.session);
                }
            }
            fields
        }
        _ => Vec::new(),
    };
    let trace_header = |s: &mut Session, last| {
        if s.traps.debug_handler() {
            s.current_command = Some(header.clone());
            if let Some(flow) = crate::traps::debug(s, last) {
                return Err(flow);
            }
        }
        if s.xtrace {
            execute::trace_line(s, last, |line| {
                line.push_str(header.text());
                if implicit_words {
                    line.push_str(" in \"$@\"");
                }
            });
        }
        Ok(())
    };
    let items = snapshot
        .as_ref()
        .map_or(items.as_slice(), |args| args.as_slice());
    let flow = if select {
        match trace_header(session, status) {
            Ok(()) => select::run(session, name, items, body, status),
            Err(flow) => flow,
        }
    } else {
        let mut items = items.iter().map(String::as_str).chain(
            literals
                .unwrap_or_default()
                .iter()
                .filter_map(|word| word.as_literal()),
        );
        repeat(session, body, status, |s, last| {
            let Some(value) = items.next() else {
                return Ok(None);
            };
            trace_header(s, last)?;
            assign_loop_item(s, name, value, false)?;
            Ok(Some(last))
        })
    };
    if snapshot.is_some() {
        drop(snapshot);
        session.positional.release_shifted();
    }
    flow
}

fn assign_loop_item(s: &mut Session, name: &str, value: &str, select: bool) -> Result<(), Flow> {
    let error = if select {
        match s.assign_target(name, value) {
            Err(error) if error != crate::session::READONLY => {
                diagnostic!("{name}: {error}");
                return Err(Flow::Discard(1));
            }
            result => result.err(),
        }
    } else if s.is_nameref(name) {
        s.assign_for_reference(name, value.to_owned()).err()
    } else if s.assign_existing_literal(name, value) {
        return Ok(());
    } else if s.readonly(name) {
        Some(crate::session::READONLY)
    } else if s.integer(name) {
        if let Err(error) = s.assign_target(name, value) {
            diagnostic!("{name}: {error}");
            return Err(Flow::Discard(1));
        }
        None
    } else {
        s.assign(name, value);
        None
    };
    if let Some(error) = error {
        diagnostic!("{name}: {error}");
        return Err(
            if (error == crate::session::READONLY && s.posix && !s.interactive)
                || s.exit_on_error() && s.tested_depth == 0
            {
                Flow::Exit(1)
            } else {
                Flow::Continue(1)
            },
        );
    }
    Ok(())
}

fn run_arithmetic_loop(
    session: &mut Session,
    init: &str,
    condition: &str,
    step: &str,
    body: &[Statement],
    status: u8,
) -> Flow {
    let header = session.current_command.clone();
    let line = session.line();
    let mut first = true;
    let arithmetic = |s: &mut Session,
                      expr: &str,
                      compiled: &crate::arithmetic::Repeated,
                      label: &std::cell::OnceCell<crate::parser::Location>,
                      last: u8|
     -> Result<i64, Flow> {
        if s.traps.debug_handler() {
            s.current_command = Some(
                label
                    .get_or_init(|| {
                        crate::parser::Location::label(format!("(({}))", expr.trim()), line)
                    })
                    .clone(),
            );
            if let Some(flow) = crate::traps::debug(s, last) {
                return Err(flow);
            }
        }
        let result = if s.xtrace {
            let expr = expr.trim_start();
            if expr.is_empty() {
                crate::arithmetic::traced("1", s, last, None)
            } else {
                crate::arithmetic::traced(expr, s, last, Some(compiled))
            }
        } else {
            compiled.run(s, last)
        };
        result.map_err(|e| {
            e.report_arithmetic("((: ");
            e.flow(s)
        })
    };
    if (session.xtrace || !init.trim().is_empty())
        && let Err(flow) = arithmetic(
            session,
            init,
            &crate::arithmetic::Repeated::Other(init, Default::default()),
            &Default::default(),
            status,
        )
    {
        return flow;
    }
    let test = crate::arithmetic::Repeated::new(condition);
    let update = crate::arithmetic::Repeated::new(step);
    let condition_label = Default::default();
    let step_label = Default::default();
    let has_step = !step.trim().is_empty();
    let empty_condition = condition.trim().is_empty();
    repeat(session, body, status, |s, last| {
        if !first && !s.traps.debug_handler() {
            s.current_command.clone_from(&header);
        }
        if !first && (s.xtrace || has_step) {
            arithmetic(s, step, &update, &step_label, last)?;
        }
        first = false;
        Ok(((!s.xtrace && empty_condition)
            || arithmetic(s, condition, &test, &condition_label, last)? != 0)
            .then_some(last))
    })
}

fn borrowed_case(pattern: &CasePattern, value: &str, session: &Session) -> Option<bool> {
    Some(match pattern {
        CasePattern::Fixed(matcher) if session.shopt.nocasematch => {
            matcher.insensitive(value, false, session)
        }
        CasePattern::Fixed(crate::pattern::Matcher::Literal(literal)) => {
            value == literal && !value.as_bytes().contains(&0)
        }
        CasePattern::Fixed(matcher) => matcher.matches_session(value, session),
        CasePattern::Extended(source, matcher) => {
            matcher.matches(value, source, session.shopt.glob.extglob, session)
        }
        CasePattern::Dynamic(word, matcher) => {
            let pattern = word.stored_parameter(session)?;
            // An initial ASCII letter or digit is literal even in extglob.
            // Reject a mismatch before scanning a long variable for syntax.
            if !session.shopt.nocasematch
                && let Some(first) = pattern.as_bytes().first()
                && first.is_ascii_alphanumeric()
                && value.as_bytes().first() != Some(first)
            {
                return Some(false);
            }
            if pattern.as_bytes().contains(&0) {
                return None;
            }
            if !word.quoted_parameter() {
                if pattern.contains(['?', '[', '\\', '(']) {
                    // Stable complex patterns belong to this arm even when many other arms run.
                    if !session.shopt.nocasematch {
                        return Some(matcher.matches_dynamic(
                            value,
                            pattern,
                            session.shopt.glob.extglob,
                            session,
                        ));
                    }
                    return Some(crate::pattern::extended::session_match(
                        value,
                        pattern,
                        session.shopt.glob.extglob,
                        session,
                    ));
                }
                if pattern.contains('*') {
                    let matcher = crate::pattern::Matcher::new(pattern);
                    return Some(if session.shopt.nocasematch {
                        matcher.insensitive(value, false, session)
                    } else {
                        matcher.matches_session(value, session)
                    });
                }
            }
            if session.shopt.nocasematch {
                crate::pattern::folded_prefix(value, pattern, session.character_locale())
                    == Some(value.len())
            } else {
                value == pattern
            }
        }
    })
}

// The index identifies where to resume if a pattern requires expansion.
fn borrowed_arm_match(
    head: &crate::parser::CaseArmHead,
    value: &str,
    session: &Session,
    locale: impl FnOnce() -> Option<crate::session::CharacterLocale>,
) -> Option<(usize, bool)> {
    if let Some(hit) = head.fixed_match(value, locale) {
        return hit.then_some((0, true));
    }
    head.patterns().iter().enumerate().find_map(|(i, pattern)| {
        match borrowed_case(pattern, value, session) {
            Some(false) => None,
            matched => Some((i, matched.is_some())),
        }
    })
}

fn run_case(
    session: &mut Session,
    header: &crate::parser::Location,
    word: Cow<'_, crate::word::Word>,
    arms: &[crate::parser::CaseArm],
    status: u8,
    tail: bool,
) -> Flow {
    if session.traps.debug_handler() {
        session.current_command = Some(crate::parser::Location::label(
            format!("{} ", header.text()),
            header.line(),
        ));
        if let Some(flow) = crate::traps::debug(session, status) {
            return flow;
        }
    }
    if session.xtrace {
        execute::trace_line(session, status, |line| line.push_str(header.text()));
    }
    let mut last = status;
    let mut remaining = arms;
    let mut first_pattern = 0;
    let mut fall_through = false;
    let value = if let Some(value) = word.stored_parameter(session) {
        // Keep borrowing for pure matches. At the first expansion or continuing
        // arm, snapshot the subject and resume at that exact pattern.
        'borrowed: {
            let stable_locale = std::cell::LazyCell::new(|| session.stable_character_locale());
            let locale = || {
                session
                    .shopt
                    .nocasematch
                    .then(|| stable_locale.unwrap_or_else(|| session.character_locale()))
            };
            let mut pending = arms;
            loop {
                if !session.shopt.nocasematch {
                    let skipped = pending
                        .iter()
                        .take_while(|arm| arm.head.short_literal_misses(value.as_bytes()))
                        .count();
                    pending = &pending[skipped..];
                }
                let Some((arm, later)) = pending.split_first() else {
                    return Flow::Continue(0);
                };
                let Some((pattern_index, matched)) =
                    borrowed_arm_match(&arm.head, value, session, locale)
                else {
                    pending = later;
                    continue;
                };
                if matched && arm.head.end() == crate::parser::CaseEnd::Stop {
                    return if arm.body.is_empty() {
                        Flow::Continue(0)
                    } else {
                        borrowed_program(session, &arm.body, status, tail)
                    };
                }
                remaining = pending;
                first_pattern = pattern_index;
                fall_through = matched;
                break 'borrowed value.to_owned();
            }
        }
    } else {
        match expand_case(session, word.into_owned(), &mut last, false) {
            Ok(value) => value,
            Err(flow) => return flow,
        }
    };
    let mut result = 0;
    for arm in remaining {
        let end = arm.head.end();
        let skip = std::mem::take(&mut first_pattern);
        let mut matched = fall_through;
        if !matched {
            if let Some(hit) = arm.head.fixed_match(&value, || session.case_match_locale()) {
                matched = hit;
            } else {
                for pattern in &arm.head.patterns()[skip..] {
                    matched = if let Some(hit) = borrowed_case(pattern, &value, session) {
                        hit
                    } else {
                        let CasePattern::Dynamic(word, _) = pattern else {
                            unreachable!()
                        };
                        match expand_case(session, word.clone(), &mut last, true) {
                            Ok(glob) => crate::pattern::extended::session_match(
                                &value,
                                &glob,
                                session.shopt.glob.extglob,
                                session,
                            ),
                            Err(f) => return f,
                        }
                    };
                    if matched {
                        break;
                    }
                }
            }
        }
        if matched {
            let stop = end == crate::parser::CaseEnd::Stop;
            if arm.body.is_empty() {
                // An empty match succeeds without changing $? for a later arm.
                result = 0;
            } else {
                match borrowed_program(session, &arm.body, last, tail && stop) {
                    Flow::Continue(code) => {
                        result = code;
                        last = code;
                    }
                    other => return other,
                }
            }
            if stop {
                break;
            }
            fall_through = end == crate::parser::CaseEnd::FallThrough;
        }
    }
    Flow::Continue(result)
}

fn run_command(session: &mut Session, command: Command, status: u8, tail: bool) -> Flow {
    match command {
        Command::LiteralAssignment(text, end) => {
            execute::literal_assignment(session, &text, end.get() as usize, status, tail)
                .unwrap_or_else(execution_error)
        }
        Command::Scalar(pair) => execute::run_scalar(Cow::Owned(*pair), status, tail, session)
            .unwrap_or_else(execution_error),
        Command::ArrayAssignment(name_len, pair) => {
            execute::run_array_assignment(name_len, Cow::Owned(*pair), status, session)
                .unwrap_or_else(execution_error)
        }
        Command::Simple(words) => execute::run_single(
            Cow::Owned(crate::parser::SimpleCommand {
                words: words.into_vec(),
                ..Default::default()
            }),
            status,
            tail,
            session,
        )
        .unwrap_or_else(execution_error),
        Command::Timed {
            posix,
            command: inner,
        } => timed(session, Cow::Owned(*inner), status, posix),
        Command::Pipeline(stages) => {
            execute::run(stages, status, tail, session).unwrap_or_else(execution_error)
        }
        Command::If(clause) => run_if(
            session,
            clause
                .branches
                .into_vec()
                .into_iter()
                .map(|(c, b)| (c.into_vec(), b.into_vec())),
            clause.otherwise.into_vec(),
            status,
            tail,
            execute_program,
        ),
        Command::While(clause) => run_while(
            session,
            clause.until,
            &clause.condition,
            &clause.body,
            status,
        ),
        Command::For(c) => run_for(
            session,
            c.select,
            &c.header,
            &c.name,
            c.words.as_deref(),
            &c.body,
            status,
        ),
        Command::Test(expr) => crate::test_expression::evaluate(&expr, session, status),
        Command::Arithmetic(expr) => crate::arithmetic::command(&expr, session, status, false),
        Command::ForArithmetic(c) => {
            run_arithmetic_loop(session, &c.init, &c.condition, &c.step, &c.body, status)
        }
        Command::Coprocess(pair) => {
            let (name, body) = *pair;
            let mut body_status = status;
            let name = match name {
                Some(word) => {
                    let expanded = match word {
                        crate::word::Word::Literal(s) => s,
                        word => {
                            let captured = std::cell::Cell::new(None);
                            let mut env =
                                crate::expansion::Expansion::new(session, status, &captured);
                            match env.subject(word) {
                                Ok(expanded) => {
                                    body_status = captured.get().unwrap_or(status);
                                    expanded
                                }
                                Err(e) => {
                                    e.report("");
                                    return e.flow(session);
                                }
                            }
                        }
                    };
                    if !crate::parser::is_identifier(&expanded) {
                        diagnostic!("`{expanded}': not a valid identifier");
                        return Flow::Continue(1);
                    }
                    expanded
                }
                None => String::from("COPROC"),
            };
            crate::execute::coprocess::launch(session, name, body, body_status).unwrap_or_else(
                |e| {
                    diagnostic!("coproc: {}", crate::builtins::os_message(&e));
                    Flow::Continue(1)
                },
            )
        }
        Command::Background(body) => {
            let mut body = body.into_vec();
            if body.len() == 1
                && !body[0].negated
                && matches!(
                    body[0].command,
                    Command::Pipeline(_) | Command::Simple(_) | Command::ArrayAssignment(..)
                )
            {
                let stages = match body.pop().unwrap().command {
                    Command::Pipeline(stages) => stages,
                    Command::Simple(words) => Box::new([crate::parser::SimpleCommand {
                        words: words.into_vec(),
                        ..Default::default()
                    }]),
                    Command::ArrayAssignment(name_len, init) => {
                        let name = init.1.text()[..name_len].to_owned();
                        Box::new([crate::parser::SimpleCommand {
                            assignments: vec![(name, crate::parser::Assignment::Array(None, init))],
                            ..Default::default()
                        }])
                    }
                    _ => unreachable!(),
                };
                execute::run_pipeline(stages, status, false, session, true).unwrap_or_else(|e| {
                    diagnostic!("{e}");
                    Flow::Continue(1)
                })
            } else {
                // The background child itself is the explicit subshell. Its PID
                // is exposed as $! and BASH_SUBSHELL increases only once.
                let parenthesized = body.len() == 1
                    && !body[0].negated
                    && matches!(body[0].command, Command::Subshell(_));
                if parenthesized {
                    let Command::Subshell(group) = body.pop().unwrap().command else {
                        unreachable!()
                    };
                    body = group.into_vec();
                }
                let ends_path = session.pending_path.is_some()
                    && !parenthesized
                    && body.len() == 1
                    && match &body[0].command {
                        Command::Pipeline(stages) => {
                            stages.iter().any(|stage| stage.compound.is_none())
                        }
                        Command::Simple(_)
                        | Command::Scalar(_)
                        | Command::ArrayAssignment(..)
                        | Command::LiteralAssignment(..) => true,
                        _ => false,
                    };
                // The child needs its own scope between stages. The parent
                // releases the first simple command's environment after fork.
                let flow =
                    crate::subshell::launch_group(session, body, status, true, parenthesized);
                if ends_path {
                    let path = session.pending_path.take();
                    session.finish_substitution_path(path);
                }
                flow
            }
        }
        Command::Group(body) => execute_program(session, body.into_vec(), status, tail),
        Command::Subshell(body) => {
            crate::subshell::launch_group(session, body.into_vec(), status, false, true)
        }
        Command::Case(c) => run_case(
            session,
            &c.header,
            Cow::Borrowed(&c.word),
            &c.arms,
            status,
            tail,
        ),
        Command::Function(pair) => {
            let (name, definition) = *pair;
            if session.posix {
                if let Some(reason) = posix_function_error(&name) {
                    diagnostic!("{name}: {reason}");
                    return if session.interactive {
                        crate::input::discard_input(session, 2)
                    } else {
                        Flow::Exit(2)
                    };
                }
            } else if !crate::parser::is_function_name(&name) {
                diagnostic!("{name}: invalid function name");
                return Flow::Continue(1);
            }
            if session.readonly_functions.contains(&name) {
                diagnostic!("{name}: readonly function");
                return Flow::Continue(1);
            }
            session.define_function(name, definition);
            Flow::Continue(0)
        }
    }
}

fn posix_function_error(name: &str) -> Option<&'static str> {
    if !crate::word::is_identifier(name) {
        Some("invalid function name")
    } else if crate::execute::special_builtin(name) {
        Some("special builtin cannot be redefined")
    } else {
        None
    }
}

pub(crate) fn expand_case(
    session: &mut Session,
    mut word: crate::word::Word,
    status: &mut u8,
    pattern: bool,
) -> Result<String, Flow> {
    let captured = std::cell::Cell::new(None);
    let mut env = crate::expansion::Expansion::new(session, *status, &captured);
    let result = if pattern {
        let first_field = !env.session.ifs().is_empty();
        word.resolve_parts(&mut env, false, !first_field).map(|()| {
            word.case_pattern(
                &|name| env.lookup(name),
                env.session.positional.as_slice(),
                env.session.shopt.glob.extglob,
                first_field,
            )
        })
    } else {
        env.subject(word)
    };
    *status = env.status();
    result.map_err(|e| {
        e.report("");
        e.flow(session)
    })
}

#[derive(Default)]
struct LoopProgram {
    visits: u8,
    commands: Vec<Option<Box<execute::PreparedCommand>>>,
}

impl LoopProgram {
    fn run(&mut self, session: &mut Session, statements: &[Statement], status: u8) -> Flow {
        if self.visits == 2 {
            for (index, stmt) in statements.iter().enumerate() {
                if let Some(command) = execute::PreparedCommand::literal_builtin(stmt, session) {
                    if self.commands.is_empty() {
                        self.commands.reserve_exact(statements.len());
                    }
                    self.commands.resize_with(index, || None);
                    self.commands.push(Some(command));
                }
            }
        }
        self.visits = self.visits.saturating_add(1);
        run_statements(
            session,
            statements.iter().map(Cow::Borrowed),
            status,
            false,
            &mut self.commands,
        )
    }
}

// Where Ctrl-C or Ctrl-Z in a foreground job takes the commands around it.
#[cold]
fn interrupted_job(session: &mut Session) -> Option<Flow> {
    if std::mem::take(&mut session.jobs.foreground_suspended) {
        // Ctrl-Z ends the loops around the job, like Bash. The next pass
        // would start another job that nobody asked for.
        let code = crate::traps::signal_status(libc::SIGTSTP);
        return (session.loop_depth > 0).then_some(Flow::Break(session.loop_depth, code));
    }
    if session.interactive && !session.traps.ignores(libc::SIGINT) {
        session.input_interrupted = true;
        if !session.traps.catches(libc::SIGINT) || session.loop_depth > 0 {
            let code = crate::traps::signal_status(libc::SIGINT);
            session.pipe_status.single(code);
            return Some(Flow::Unwind(code));
        }
    }
    None
}

fn repeat(
    session: &mut Session,
    body: &[Statement],
    mut last: u8,
    mut next: impl FnMut(&mut Session, u8) -> Result<Option<u8>, Flow>,
) -> Flow {
    session.loop_depth += 1;
    let mut result = 0;
    let mut cache = LoopProgram::default();
    let flow = loop {
        if session.noexec {
            break Flow::Continue(0);
        }
        if crate::interrupted() {
            break Flow::Unwind(crate::traps::signal_status(libc::SIGINT));
        }
        let step = match next(session, last) {
            Ok(None) => break Flow::Continue(result),
            Ok(Some(status)) => cache.run(session, body, status),
            Err(Flow::Continue(code)) => break Flow::Continue(code),
            Err(flow) => flow,
        };
        match step {
            Flow::Continue(code) => {
                result = code;
                last = code;
            }
            Flow::Break(1, code) => break Flow::Continue(code),
            Flow::LoopContinue(1) => {
                result = 0;
                last = 0;
            }
            Flow::Break(n, code) => break Flow::Break(n - 1, code),
            Flow::LoopContinue(n) => break Flow::LoopContinue(n - 1),
            flow => break flow,
        }
    };
    session.loop_depth -= 1;
    flow
}

pub fn call_function(
    session: &mut Session,
    argv: Vec<String>,
    status: u8,
    replace_last: bool,
) -> Flow {
    call_with_bindings(
        session,
        argv,
        status,
        replace_last,
        &mut Default::default(),
        false,
    )
}

pub(crate) fn call_with_bindings(
    session: &mut Session,
    argv: Vec<String>,
    status: u8,
    replace_last: bool,
    bindings: &mut crate::session::Bindings,
    redirect_word: bool,
) -> Flow {
    let mut arguments = argv.into_iter();
    let name = arguments.next().expect("function name");
    if session.function_nesting_full() {
        let bound = session.function_nesting_bound();
        if bound > 0 && session.function_depth - session.substitution_scopes >= bound {
            diagnostic!("{name}: maximum function nesting level exceeded ({bound})");
        } else {
            diagnostic!("{name}: function nesting limit exceeded");
        }
        return Flow::Unwind(1);
    }
    let Some(function) = session.functions.get(&name).cloned() else {
        diagnostic!(
            "{}: command not found",
            crate::word::quote::printable(&name)
        );
        return Flow::Continue(127);
    };
    // A function executes with its bound IFS when a redirection on the call
    // or definition expands a word. Restore the enclosing separator when
    // the body leaves the original binding unwritten.
    let enclosing_ifs = session
        .prefix_ifs
        .take_if(|_| {
            if redirect_word {
                return true;
            }
            let [statement] = function.definition.body.statements() else {
                return false;
            };
            statement.single_stage().is_some_and(|stage| {
                stage.compound.is_some() && crate::execute::expands_read_redirect(&stage.redirects)
            })
        })
        .map(|ifs| (ifs, session.watch_redirect_ifs()));
    let traced = session.traced_functions.contains(&name);
    let callsite = session.current_command.clone();
    let caller_signal_line = session.signal_line;
    session.call_lines.push(session.line());
    session.source_names.push(function.source);
    session.function_names.push(name);
    let outer_loop = session.loop_depth;
    if session.shopt.compat > 43 {
        session.loop_depth = 0;
    }
    session.enter_function(bindings);
    let tracked = session.shopt.extdebug;
    if tracked {
        session
            .debug_base
            .get_or_init(|| session.positional.as_slice().to_vec());
    } else if session.shopt.compat <= 44 {
        session.debug_base.get_or_init(Vec::new);
    }
    let outer_set_args = std::mem::take(&mut session.source_set_args);
    let old = std::mem::replace(
        &mut session.positional,
        crate::session::Positional::owned(arguments),
    );
    if tracked {
        session
            .debug_args
            .push(crate::session::DebugArguments::Positional(
                session.positional.snapshot(),
            ));
    }
    let hidden = session
        .traps
        .enter_function(session.errtrace, session.functrace || traced);
    let entry = if session.traps.debug_handler() {
        let old = session
            .signal_line
            .replace(function.definition.location.line());
        let flow = crate::traps::debug(session, status);
        session.signal_line = old;
        flow
    } else {
        None
    };
    let flow = entry.unwrap_or_else(|| {
        run_statements(
            session,
            function
                .definition
                .body
                .statements()
                .iter()
                .map(Cow::Borrowed),
            status,
            replace_last,
            &mut [],
        )
    });
    if matches!(flow, Flow::Continue(_)) && session.traps.return_handler() {
        session.signal_line = Some(function.definition.location.line());
    }
    let flow = crate::traps::leaving_scope(session, flow);
    let flow = crate::traps::returning(session, flow);
    session.traps.leave_function(hidden);
    session.signal_line = caller_signal_line;
    session.positional = old;
    session.source_set_args = outer_set_args;
    if tracked {
        session.debug_args.pop();
    }
    session.leave_function();
    if let Some((caller, watch)) = enclosing_ifs
        && session.redirect_ifs_unwritten(watch)
    {
        session.prefix_ifs = Some(caller);
    }
    session.loop_depth = outer_loop;
    if matches!(flow, Flow::Continue(1..) | Flow::Return(1..))
        && session.traps.error_handler()
        && let (Some(inner), Some(caller)) = (&mut session.current_command, &callsite)
    {
        // ERR sees the failed command's text, with LINENO at the call site.
        inner.set_line(caller.line());
    } else {
        session.current_command = callsite;
    }
    session.pop_call_site();
    match flow {
        Flow::Return(code) => Flow::Continue(code),
        other => other,
    }
}
