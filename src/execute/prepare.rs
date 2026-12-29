use super::*;

#[derive(Default)]
pub(crate) struct PreparedCommand {
    pub(super) missing_hook: bool,
    pub(super) missing_path: bool,
    pub(super) enclosing_redirect_depth: bool,
    pub(super) deferred_redirects: Vec<Redirect<Word>>,
    pub(super) resolved: Option<PathBuf>,
    // Count from the end so removing command/builtin prefixes preserves identity.
    pub(super) expanded_subscripts: Vec<usize>,
    pub(super) compound: Option<std::rc::Rc<crate::parser::Command>>,
    pub(super) search: lookup::Search,
    pub(super) default_path: bool,
    pub(super) words: Vec<String>,
    pub(super) redirects: Vec<Redirect>,
    pub(super) assignments: Vec<(String, String)>,
    pub(super) preapplied_trace_fd: Option<Option<std::os::fd::RawFd>>,
    pub(super) prefix_arrays: crate::session::array::PrefixArrays,
    pub(super) empty_status: u8,
    pub(super) environment: external::ChildEnvironment,
    pub(super) read_redirect_word: bool,
    pub(super) reusable_words: bool,
    pub(super) literal_has_keywords: bool,
    pub(super) literal_has_braces: bool,
    refresh: std::ops::Range<usize>,
    pub(super) line_sizes: Option<Box<crate::session::LineSizes>>,
}

// Compare long unchanged fields a block at a time. A bytewise libc
// memcmp otherwise dominates repeated expansion on static musl.
fn same_argument(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() || a.last() != b.last() {
        return false;
    }
    let (a, tail) = a.as_chunks::<32>();
    let (b, rest) = b.as_chunks::<32>();
    a.iter().zip(b).all(|(x, y)| x == y) && tail == rest
}

// Assignment expansion can return a borrowed slice. Reuse that evaluator
// only when quoting also guarantees exactly one argument, even if empty.
// Read the live binding every time, including after a scope change.
fn loop_argument<'a>(word: &'a Word, session: &'a Session) -> Option<&'a str> {
    use crate::word::Part;
    if let Some(value) = word.stored_single_field_parameter(session) {
        return Some(value);
    }
    let Word::Expanded(parts) = word else {
        return None;
    };
    match parts.as_slice() {
        _ if word.quoted_parameter()
            && word
                .single_parameter()
                .is_some_and(|name| name.ends_with(']')) => {}
        [Part::Trim(t)] if t.quoted => {}
        [Part::Modify(m)] if m.quoted => {}
        [Part::Alternative(a)] if a.quoted && plain_word_text(&a.word).is_some() => {}
        _ => return None,
    }
    resolve_simple_rhs(session, word, &mut [0; 128], None)
}

// A concatenation of literal text and quoted scalars produces one field.
// Only the destination survives a call. Read even the first binding afresh.
fn joined_argument(word: &Word, session: &Session, mut slot: Option<&mut String>) -> Option<()> {
    use crate::word::Part;
    let Word::Expanded(parts) = word else {
        return None;
    };
    if parts.len() < 2 {
        return None;
    }
    let mut parameter = false;
    if let Some(s) = slot.as_deref_mut() {
        s.clear();
    }
    for part in parts.iter() {
        let text = match part {
            Part::Text(s) => s.as_str(),
            Part::Parameter { name, quoted: true } if crate::word::is_identifier(name) => {
                parameter = true;
                session.referenced_scalar(name)?
            }
            _ => return None,
        };
        if let Some(s) = slot.as_deref_mut() {
            s.push_str(text);
        }
    }
    if let Some(s) = slot
        && s.capacity() > 64 * 1024
        && s.len() < s.capacity() / 4
    {
        s.shrink_to_fit();
    }
    parameter.then_some(())
}

impl PreparedCommand {
    pub(crate) fn literal_builtin(
        statement: &crate::parser::Statement,
        session: &mut Session,
    ) -> Option<Box<Self>> {
        let (raw_words, raw_redirects, raw_assignments, has_keywords) = match &statement.command {
            crate::parser::Command::Simple(words) => (&words[..], &[][..], &[][..], false),
            _ => {
                let cmd = statement.single_stage()?;
                if cmd.compound.is_some() {
                    return None;
                }
                (
                    &cmd.words[..],
                    &cmd.redirects[..],
                    &cmd.assignments[..],
                    !cmd.keyword_args.is_empty(),
                )
            }
        };
        let name = raw_words.first()?.as_literal()?;
        let command_query = raw_words
            .get(1)
            .and_then(Word::as_literal)
            .is_some_and(|flag| matches!(flag, "-v" | "-V"));
        let set_args = name == "set"
            && raw_words.get(1).and_then(Word::as_literal) == Some("--")
            && raw_redirects.is_empty()
            && raw_assignments.is_empty();
        if name == "builtin"
            || name == "set" && !set_args
            || name == "command" && !command_query
            || !(builtin_names().contains(&name)
                || name.starts_with('/') && raw_redirects.is_empty() && raw_assignments.is_empty())
        {
            return None;
        }
        let mut assignments = Vec::new();
        if !raw_assignments.is_empty() {
            if raw_assignments.len() > 8
                || special_builtin(name)
                || !builtin_names().contains(&name)
            {
                return None;
            }
            assignments.reserve_exact(raw_assignments.len());
            for (key, assign) in raw_assignments {
                let crate::parser::Assignment::Scalar(Word::Literal(value)) = assign else {
                    return None;
                };
                if key.ends_with('+')
                    || !crate::word::is_identifier(key)
                    || matches!(key.as_str(), "POSIXLY_CORRECT" | "PATH")
                    || assignments.iter().any(|(seen, _)| seen == key)
                {
                    return None;
                }
                assignments.push((key.clone(), value.clone()));
            }
        }
        let mut words = Vec::with_capacity(raw_words.len());
        let mut literal_has_braces = false;
        let mut refresh = 0..0;
        let simple_output =
            matches!(name, "printf" | "echo" | ":" | "[" | "test") && assignments.is_empty();
        for word in raw_words {
            if let Some(text) = word.as_literal() {
                words.push(text.to_owned());
            } else if simple_output
                && (loop_argument(word, session).is_some()
                    || joined_argument(word, session, None).is_some())
            {
                // Read these together just before each invocation, including the first.
                if refresh.is_empty() {
                    refresh.start = words.len();
                }
                refresh.end = words.len() + 1;
                words.push(String::new());
            } else if session.shopt.braceexpand
                && statement.location.text().len() <= 1024
                && let Word::Expanded(parts) = word
                && {
                    let room = 256usize.saturating_sub(words.len());
                    crate::word::brace::append_borrowed_product(parts, &mut words, room)
                }
            {
                literal_has_braces = true;
            } else {
                return None;
            }
        }
        // A brace product can change the argv index of subsequent words.
        if !refresh.is_empty() && literal_has_braces {
            return None;
        }
        let redirects = if raw_redirects.is_empty() {
            Vec::new()
        } else {
            // A literal redirect can reuse its parsed path or fd, but its open,
            // duplicate, move or close must still happen on every iteration.
            if session.noclobber
                || raw_redirects.iter().any(|r| {
                    r.variable.is_some()
                        || r.word.as_literal().is_none()
                        || matches!(r.target, Target::HereDoc { expand: true })
                })
            {
                return None;
            }
            let captured = std::cell::Cell::new(None);
            prepare_redirects(
                raw_redirects.to_vec(),
                &mut Expansion::new(session, 0, &captured),
            )
            .ok()?
        };
        // Literal target spellings never change. Only cache their syntax and
        // predicted byte counts. Values, attributes and IFS remain live.
        let line_sizes = if redirects.is_empty() && matches!(name, "read" | "mapfile" | "readarray")
        {
            Some(Box::new(crate::session::LineSizes::for_command(&words)))
        } else {
            None
        };
        Some(Box::new(Self {
            line_sizes,
            read_redirect_word: expands_read_redirect(raw_redirects),
            reusable_words: true,
            literal_has_keywords: has_keywords,
            literal_has_braces,
            refresh,
            words,
            redirects,
            assignments,
            ..Self::default()
        }))
    }

    pub(crate) fn run_literal(
        &mut self,
        statement: &crate::parser::Statement,
        session: &mut Session,
        status: u8,
    ) -> Option<Flow> {
        if session.pending_path.is_some()
            || self.literal_has_braces && !session.shopt.braceexpand
            || session.keyword && self.literal_has_keywords
            || session.xtrace
            || session.jobs.controlling()
        {
            return None;
        }
        // Only reuse argv here. DEBUG must still run before expansion, and
        // read must install its temporary IFS and dispatch signals as usual.
        if session.traps.observes_commands() {
            if session.traps.in_action()
                || session.traps.debug_handler()
                || !self.redirects.is_empty()
            {
                return None;
            }
            match (self.words[0].as_str(), self.assignments.as_slice()) {
                (
                    ":" | "true" | "false" | "echo" | "printf" | "test" | "[" | "set" | "read",
                    [],
                ) => {}
                ("read", [(key, _)]) if key == "IFS" => {}
                _ => return None,
            }
        }
        if !self.assignments.is_empty()
            && (session.functions.contains_key(&self.words[0])
                || session.disabled_builtins.contains(&self.words[0])
                || self.assignments.iter().any(|(key, _)| {
                    session.readonly(key) || session.is_nameref(key) || session.integer(key)
                }))
        {
            return None;
        }
        if session.noclobber && self.redirects.iter().any(|r| r.target == Target::Write) {
            return None;
        }
        let mut transfer_last = false;
        if !self.refresh.is_empty() {
            let name = &self.words[0];
            if session.functions.contains_key(name)
                || session.disabled_builtins.contains(name)
                || session.is_nameref("GLOBIGNORE")
            {
                return None;
            }
            let all_words: &[Word] = match &statement.command {
                crate::parser::Command::Simple(words) => words,
                _ => &statement.single_stage()?.words,
            };
            let raw = &all_words[self.refresh.clone()];
            let slots = &mut self.words[self.refresh.clone()];
            // Resolve each field once in bounded batches. A failed refresh
            // never dispatches partial argv. Joined words rebuild their slot
            // from scratch on the next visit.
            for (raw, slots) in raw.chunks(8).zip(slots.chunks_mut(8)) {
                let mut fields = [None; 8];
                for ((word, slot), field) in raw.iter().zip(slots.iter_mut()).zip(fields.iter_mut())
                {
                    // This same word already produced exactly one field.
                    // Unquoted expansions must still check the current IFS.
                    if word.as_literal().is_some()
                        || slot.len() >= 256
                            && word.stored_parameter(session).is_some_and(|value| {
                                same_argument(value.as_bytes(), slot.as_bytes())
                            })
                            && (word.quoted_parameter()
                                || !session.is_nameref("IFS")
                                    && session.ifs().as_ref() == crate::word::DEFAULT_IFS)
                    {
                        continue;
                    }
                    *field = loop_argument(word, session);
                    if field.is_none() {
                        joined_argument(word, session, Some(slot))?;
                    }
                }
                for (slot, field) in slots.iter_mut().zip(fields) {
                    if let Some(value) = field {
                        crate::session::copy_text(slot, value);
                    }
                }
            }
            // A large unquoted field can skip splitting on its next
            // visit only if we keep the previously validated bytes.
            transfer_last = self.refresh.end == self.words.len()
                && self.words.last().is_some_and(|s| s.len() >= 8192)
                && raw.last().is_some_and(Word::quoted_parameter);
        }
        let selected = builtin(self, status, session);
        if selected.is_none() && self.words[0].starts_with('/') && self.redirects.is_empty() {
            let scope = session.substitutions.scope();
            let _interrupt = crate::traps::ForegroundInterrupt::new(session, true);
            let result = start(
                self,
                StagePipes::default(),
                status,
                session,
                Default::default(),
            )
            .and_then(|stage| match stage {
                Stage::Child(pid) | Stage::GroupedChild(pid) => wait_foreground(pid, session),
                Stage::Status(code) => Ok(code),
            });
            session.substitutions.finish(scope, &mut session.traps);
            session.remember_literal_argument(&self.words);
            return Some(Flow::Continue(result.unwrap_or_else(|e| {
                diagnostic!("{e}");
                1
            })));
        }
        let selected = selected?;
        // The raw reader can elide a temporary empty IFS for one plain target.
        if matches!(selected, Builtin::Read)
            && let Some(sizes) = &mut self.line_sizes
            && sizes.literal_names
            && matches!(self.assignments.as_slice(), [(key, value)] if key == "IFS" && value.is_empty())
            && self.words.len() == 3
            && !session.interactive
            && !session.traps.active()
            && !session.is_nameref("TMOUT")
            && session.plain_read_target(&self.words[2])
        {
            let flow = session.read_line(&self.words[1..], status, sizes);
            session.remember_literal_argument(&self.words);
            return Some(flow);
        }
        if matches!(selected, Builtin::Set) {
            // set -- consumes its argv. Keep the loop template immutable and
            // reuse the storage of the live positional arguments on replacement.
            session.positional.replace_literals(&self.words[2..]);
            session.source_set_args = true;
            session.remember_literal_argument(&self.words);
            return Some(Flow::Continue(0));
        }
        if matches!(selected, Builtin::Function) {
            return None;
        }
        let scope = session.substitutions.scope();
        let flow = if matches!(selected, Builtin::Read)
            && self.assignments.is_empty()
            && session.function_depth == 0
            && let Some(sizes) = self.line_sizes.as_deref_mut()
            && sizes.literal_names
        {
            let _status = crate::ScopedCell::enter(&crate::arithmetic::DATA_STATUS, status);
            session.read(&self.words[1..], None, status, false, Some(sizes))
        } else {
            run_builtin(selected, self, session, status, false).unwrap_or_else(|e| {
                diagnostic!("{e}");
                Flow::Continue(1)
            })
        };
        session.substitutions.finish(scope, &mut session.traps);
        if transfer_last && let Some(slot) = self.words.last_mut() {
            // This argument is rebuilt on every visit. Transfer it to $_
            // and clear the recycled slot so it cannot pass a reuse check.
            std::mem::swap(slot, session.last_argument.get_or_insert_with(String::new));
            slot.clear();
        } else {
            session.remember_literal_argument(&self.words);
        }
        Some(flow)
    }

    pub(super) fn cacheable(&self) -> bool {
        !self.default_path && !self.assignments.iter().any(|(k, _)| k == "PATH")
    }
    // Bash invokes this function only for a missing PATH command. A present
    // but non-executable file and an explicit pathname keep their exec errors.
    pub(super) const MISSING_HOOK: &'static str = "command_not_found_handle";

    pub(super) fn select_missing_hook(&mut self) {
        self.words.insert(0, Self::MISSING_HOOK.to_owned());
        self.search = lookup::Search::Normal;
        self.missing_hook = true;
    }

    pub(super) fn prepare_missing_hook(&mut self, session: &Session) -> bool {
        let Some(name) = self.words.first() else {
            return false;
        };
        if lookup::path_unset(&lookup::path(self, session), self, session)
            || !session.functions.contains_key(Self::MISSING_HOOK)
            || name.contains('/')
            || self.cached_path(session, name).is_some()
        {
            return false;
        }
        if self.missing_path {
            self.select_missing_hook();
            return true;
        }
        match hash::search_in(name, session, &lookup::path(self, session)) {
            Err(hash::Absent) => {
                self.select_missing_hook();
                true
            }
            Ok(path) => {
                if self.cacheable() {
                    self.resolved = path.map(|entry| entry.path);
                }
                false
            }
        }
    }

    pub(super) fn cached_path<'a>(&'a self, session: &'a Session, name: &str) -> Option<&'a Path> {
        if name.contains('/') {
            return None;
        }
        self.resolved.as_deref().or_else(|| {
            if session.substitution_path || !self.cacheable() {
                return None;
            }
            session.hashes.get(name, session).filter(|path| {
                !(session.posix || session.shopt.checkhash) || lookup::executable(path)
            })
        })
    }
}

// A repeatedly executed command owns its final argv. Clone only words whose
// expansion needs mutable parts, retaining the ordinary splitting and globbing rules.
pub(super) fn borrowed_arguments(
    raw: &[Word],
    session: &mut Session,
    status: u8,
) -> Result<PreparedCommand, crate::expansion::Error> {
    let captured = Cell::new(None);
    let mut exp = Expansion::new(session, status, &captured);
    let mut words = Vec::with_capacity(raw.len());
    let mut marked = Vec::new();
    for word in raw {
        if let Some(s) = word.as_literal() {
            words.push(s.to_owned());
        } else if matches!(word, Word::Expanded(parts) if matches!(parts.as_slice(), [crate::word::Part::Parameter { quoted: true, .. }]))
            && let Some(s) = word.stored_parameter(exp.session)
        {
            words.push(s.to_owned());
        } else if let Word::Expanded(parts) = word
            && let [crate::word::Part::Substitution { body, quoted: true }] = parts.as_slice()
        {
            crate::parser::check_expansion_stack()
                .map_err(|e| crate::expansion::Error::discard(e.message()))?;
            words.push(exp.capture_substitution(body)?);
            if !exp.session.noglob {
                exp.session.refresh_referenced_globignore();
            }
        } else {
            if exp.braceexpand
                && let Word::Expanded(parts) | Word::Declaration(parts) = word
                && crate::word::brace::append_borrowed_product(parts, &mut words, usize::MAX)
            {
                continue;
            }
            let start = words.len();
            exp.append_fields(word.clone(), &mut words)?;
            if word.array_reference_argument() && words.len() == start + 1 {
                marked.push(start);
            }
        }
    }
    prepare_expanded(
        SimpleCommand::default(),
        (words, marked),
        session,
        status,
        CommandContext::Shell,
        &captured,
    )
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum CommandContext {
    Shell,
    BackgroundJobSpec,
    ForegroundStage,
    Child,
    Pipeline,
}

pub(super) fn prepare(
    mut raw: SimpleCommand<Word>,
    session: &mut Session,
    last_status: u8,
    context: CommandContext,
) -> Result<PreparedCommand, crate::expansion::Error> {
    let captured = Cell::new(None);
    let words = expand_command_words(&mut raw, session, last_status, &captured)?;
    prepare_expanded(raw, words, session, last_status, context, &captured)
}

// The option is evaluated at execution: a previously parsed function may
// be called both with and without -k. Only syntactic assignments qualify.
pub(super) fn separate_keyword_arguments(raw: &mut SimpleCommand<Word>) {
    let first_array = raw
        .assignments
        .iter()
        .position(|(_, a)| matches!(a, Assignment::Array(Some(_), ..)));
    if raw.keyword_args.is_empty() && first_array.is_none() {
        return;
    }
    let mut arrays = first_array
        .map(|i| raw.assignments.split_off(i))
        .unwrap_or_default()
        .into_iter()
        .peekable();
    let keywords = std::mem::take(&mut raw.keyword_args);
    let mut indices = 0..;
    raw.words.retain_mut(|word| {
        let index = indices.next().unwrap();
        if let Some(key) = keywords.key(index, word) {
            if key.contains('[') {
                diagnostic!("{key}: not a valid identifier");
                return false;
            }
            let key = key.to_owned();
            if word.remove_assignment_prefix(key.len() + 1).is_none() {
                return true;
            }
            let value = std::mem::take(word);
            raw.assignments.push((key, Assignment::Scalar(value)));
            false
        } else if let Some((key, Assignment::Array(_, payload))) =
            arrays.next_if(|(_, a)| matches!(a, Assignment::Array(Some(pos), ..) if *pos == index))
        {
            raw.assignments
                .push((key, Assignment::Array(None, payload)));
            false
        } else {
            true
        }
    });
}

pub(super) fn expand_command_words(
    raw: &mut SimpleCommand<Word>,
    session: &mut Session,
    last_status: u8,
    captured: &Cell<Option<u8>>,
) -> Result<(Vec<String>, Vec<usize>), crate::expansion::Error> {
    let mut words: Vec<String> = Vec::with_capacity(raw.words.len());
    let mut marked = Vec::new();
    if session.posix && !raw.keyword_args.is_empty() {
        for (index, word) in raw.words.iter_mut().enumerate() {
            if raw.keyword_args.key(index, word).is_some()
                && let Word::Expanded(parts) = word
            {
                for part in parts.iter_mut() {
                    if let crate::word::Part::Tilde(tilde) = part {
                        *part = crate::word::Part::Text(std::mem::take(tilde));
                    }
                }
            }
        }
    }
    let mut original = Expansion::new(session, last_status, captured);
    let mut operands = raw
        .assignments
        .iter_mut()
        .filter_map(|(name, assignment)| match assignment {
            Assignment::Array(Some(position), data) => {
                let (parts, source) = data.as_mut();
                Some((name, position, parts, source))
            }
            _ => None,
        })
        .peekable();
    // Bash classifies assignment builtins before expanding any command word.
    // A current-shell substitution may change the enabled set during expansion.
    let declaration_enabled = operands.peek().is_some()
        && raw
            .words
            .first()
            .and_then(Word::as_literal)
            .is_some_and(|name| !original.session.disabled_builtins.contains(name));
    for (index, word) in std::mem::take(&mut raw.words).into_iter().enumerate() {
        if let Some((name, position, parts, source)) =
            operands.next_if(|(_, pos, ..)| **pos == index)
        {
            *position = words.len();
            if !declaration_enabled {
                let word =
                    crate::parser::subscript_word(source.text(), true).map_err(|e| e.message())?;
                original.append_fields(word, &mut words)?;
                continue;
            }
            let append = name.ends_with('+');
            let key = name.strip_suffix('+').unwrap_or(name);
            let options = parts.take_declaration_options();
            let options = options.as_deref().map(Vec::as_slice).unwrap_or_default();
            let associative = original
                .session
                .declaration_inherits_type(key, &words[0], options);
            let items = original.array_items(std::mem::take(parts), associative, true)?;
            // Bash installs each compound declaration at its word position.
            // Later arguments and prefix assignments see the result. Scalar
            // declaration arguments remain assignments for the builtin itself.
            let Word::Literal(word) = word else {
                unreachable!("array operand placeholder")
            };
            words.push(word);
            let flow = original.session.declare(
                &words[0],
                &words[1..],
                Some((append, &items, options)),
                last_status,
                &mut Default::default(),
            );
            match flow {
                Flow::Continue(0) => {}
                Flow::Continue(_)
                    if original.session.function_depth != 0
                        && matches!(words[0].as_str(), "declare" | "local" | "typeset") => {}
                Flow::Continue(code) => {
                    return Err(crate::expansion::Error::control(Flow::Discard(code)));
                }
                flow => return Err(crate::expansion::Error::control(flow)),
            }
            continue;
        }
        match word {
            Word::Literal(word) => words.push(word),
            word => {
                let mark = word.array_reference_argument();
                let start = words.len();
                original.append_fields(word, &mut words)?;
                if mark && words.len() == start + 1 {
                    marked.push(start);
                }
            }
        }
    }
    Ok((words, marked))
}

pub(super) fn prepare_expanded(
    raw: SimpleCommand<Word>,
    (words, mut marked): (Vec<String>, Vec<usize>),
    session: &mut Session,
    last_status: u8,
    context: CommandContext,
    captured: &Cell<Option<u8>>,
) -> Result<PreparedCommand, crate::expansion::Error> {
    let standalone = context != CommandContext::Pipeline;
    // A lone assignment has no following word, redirect or trace that needs a copy.
    let direct_assignment = standalone
        && words.is_empty()
        && raw.assignments.len() == 1
        && raw.compound.is_none()
        && raw.redirects.is_empty()
        && !session.xtrace;
    let mut assignments = if direct_assignment {
        Vec::new()
    } else {
        Vec::with_capacity(raw.assignments.len())
    };
    let mut traced_operands = Vec::new();
    // Each assignment sees its predecessors, while command arguments saw the
    // outer environment. Standalone assignments persist even on redirect failure.
    let mut prefix_arrays = crate::session::array::PrefixArrays::default();
    let mut prefix_ifs = crate::expansion::PrefixSettings::default();
    let typed_assignment = words.is_empty()
        || session.posix
            && words
                .first()
                .is_some_and(|word| super::special_builtin(word));
    for (mut key, word) in raw.assignments {
        let mut exp = Expansion::with_assignments(
            session,
            last_status,
            captured,
            &mut assignments,
            standalone && words.is_empty(),
        );
        let append = key.ends_with('+');
        if append {
            key.pop();
        }
        match word {
            Assignment::Array(operand, data) => {
                let (parts, source) = *data;
                if let Some(index) = operand {
                    if exp.session.xtrace {
                        traced_operands.push((index, source));
                    }
                    continue;
                }
                if exp.session.xtrace {
                    trace_line(exp.session, last_status, |out| out.push_str(source.text()));
                }
                if standalone && words.is_empty() {
                    exp.assign_array(&key, append, parts)?;
                    continue;
                }
                let target = exp
                    .session
                    .reference_name(&key)
                    .map_err(|error| crate::expansion::Error::from(error).in_expression(&key))?;
                if exp.session.readonly(&target) {
                    return Err(crate::expansion::Error::readonly(&key));
                }
                if !words.is_empty() {
                    let mut text = if append {
                        exp.lookup(&key).unwrap_or_default()
                    } else {
                        String::new()
                    };
                    exp.with_staged_bindings(&mut prefix_arrays, &mut prefix_ifs, |exp| {
                        text.push('(');
                        for (i, item) in parts.indexed_words().enumerate() {
                            let (index, mut word) = item?;
                            if i != 0 {
                                text.push(' ');
                            }
                            if let Some(index) = index {
                                text.push('[');
                                text.push_str(&exp.key(&index.index)?);
                                text.push_str(if index.append { "]+=" } else { "]=" });
                            }
                            // This command environment entry is a scalar. Preserve
                            // tildes, braces and globs while expanding substitutions.
                            if let Word::Expanded(parts) = &mut word {
                                for part in parts.iter_mut() {
                                    if let crate::word::Part::Tilde(s) = part {
                                        *part = crate::word::Part::Text(std::mem::take(s));
                                    }
                                }
                            }
                            text.push_str(&exp.scalar(word)?);
                        }
                        Ok(())
                    })?;
                    text.push(')');
                    crate::expansion::prefix_setting(&mut prefix_ifs, &key, &words, exp.session);
                    prefix_arrays.set_scalar(&key, &text);
                    assignments.push((key, text));
                    continue;
                }
                let associative = exp.session.is_associative(&key);
                exp.with_staged_bindings(&mut prefix_arrays, &mut prefix_ifs, |view| {
                    view.array_items(parts, associative, false)
                })?;
            }
            Assignment::Scalar(mut word) => {
                if direct_assignment && key.ends_with(']') {
                    let suffix = if append {
                        word.as_literal()
                    } else {
                        word.literal_element_suffix(&key)
                    };
                    if suffix.is_some_and(|s| exp.session.append_literal_element(&key, s)) {
                        continue;
                    }
                }
                let append =
                    append || direct_assignment && word.take_append_suffix(&key, exp.session);
                let value = match word {
                    Word::Literal(text) => text,
                    word if let Some(value) = word.single_parameter().and_then(|name| {
                        prefix_arrays
                            .scalar(name)
                            .unwrap_or_else(|| exp.temporary_scalar(name))
                    }) =>
                    {
                        value.to_owned()
                    }
                    word => exp.prefix_scalar_word(word, &mut prefix_arrays, &mut prefix_ifs)?,
                };
                if exp.session.xtrace {
                    trace_line(exp.session, last_status, |out| {
                        out.push_str(&key);
                        out.push_str(if append { "+=" } else { "=" });
                        out.push_str(&trace_word(&value));
                    });
                }
                let mut stored_index = false;
                match exp.session.reference_name(&key) {
                    Ok(std::borrow::Cow::Owned(resolved)) => {
                        stored_index = !key.contains('[');
                        key = resolved;
                    }
                    Ok(_) => {}
                    Err(error) if crate::session::array::subscript(&key).is_some() => {
                        return Err(crate::expansion::Error::from(error).in_expression(&key));
                    }
                    Err(error) if exp.session.function_depth == 0 => {
                        return Err(crate::expansion::Error::fatal(
                            format!("warning: {key}: {error}"),
                            1,
                        ));
                    }
                    Err(error) => {
                        diagnostic!("warning: {key}: {error}");
                        continue;
                    }
                }
                let target = crate::session::array::subscript(&key);
                let base = target.map_or(key.as_str(), |(base, _)| base);
                if exp.session.readonly(base) {
                    let error = crate::expansion::Error::readonly(base);
                    if words.is_empty() || exp.session.posix {
                        return Err(error);
                    }
                    diagnostic!("{error}");
                    continue;
                }
                if target.is_some_and(|(_, index)| index.is_empty()) {
                    return Err(crate::expansion::Error::discard(format!(
                        "{key}: bad array subscript"
                    )));
                }
                if let Some((base, _)) = target
                    && exp.session.is_nameref(base)
                {
                    return Err(crate::expansion::Error::discard(format!(
                        "{base}: invalid name reference"
                    )));
                }
                if target.is_some() && !words.is_empty() {
                    diagnostic!("{key}: not a valid identifier");
                    continue;
                }
                if let Some((base, subscript)) = target
                    && exp.session.is_associative(base)
                {
                    if standalone {
                        let element = if stored_index {
                            crate::arithmetic::data_key(subscript, &mut exp)?
                        } else {
                            exp.expanded_key(subscript)?
                        };
                        if element.is_empty() {
                            return Err(crate::expansion::Error::fatal(
                                format!("{key}: bad array subscript"),
                                1,
                            ));
                        }
                        let key = element;
                        if append
                            && exp.session.append_element_text(
                                base,
                                crate::session::array::Element::Key(&key),
                                &value,
                            )
                        {
                            continue;
                        }
                        let old = append
                            .then(|| exp.session.assoc_value(base, &key).map(str::to_owned))
                            .flatten();
                        let value = if (typed_assignment || append) && exp.session.integer(base) {
                            exp.session.integer_value(old.as_deref(), &value, append)?
                        } else if append {
                            old.unwrap_or_default() + &value
                        } else {
                            value
                        };
                        exp.session.assign_key(base, key, value)?;
                    }
                    continue;
                }
                let index = if let Some((_, subscript)) = target {
                    if !standalone {
                        continue;
                    }
                    let n = if let Some(n) = Session::plain_decimal(subscript) {
                        n
                    } else if stored_index {
                        crate::arithmetic::data_index(subscript, &mut exp)?
                    } else {
                        exp.arithmetic(subscript)?
                    };
                    Some(exp.session.relative_index(base, n).map_err(|_| {
                        crate::expansion::Error::discard(format!("{key}: bad array subscript"))
                    })?)
                } else {
                    None
                };
                let old = |exp: &Expansion<'_>| match index {
                    Some(i) => exp.session.element(base, i),
                    None => exp.lookup(&key),
                };
                let value = if (typed_assignment || append)
                    && exp.session.integer(base)
                    && (append || index.is_some() || !exp.session.live_text_setter(base))
                {
                    let previous = append.then(|| old(&exp).unwrap_or_default());
                    exp.with_staged_bindings(&mut prefix_arrays, &mut prefix_ifs, |view| {
                        let initial = match previous {
                            Some(text) => view.arithmetic_value(&text)?,
                            None => 0,
                        };
                        Ok(initial
                            .wrapping_add(view.arithmetic_value(&value)?)
                            .to_string())
                    })?
                } else if append {
                    if let Some(i) = index {
                        if exp.session.append_element_text(
                            base,
                            crate::session::array::Element::Indexed(i),
                            &value,
                        ) {
                            continue;
                        }
                    } else if direct_assignment && exp.session.append_plain_scalar(&key, &value) {
                        continue;
                    }
                    old(&exp).unwrap_or_default() + &value
                } else {
                    value
                };
                if let Some(i) = index {
                    session.assign_element(base, i, value);
                    session.check_missing_history_size(base);
                    continue;
                }
                if session.is_nameref(&key) && !Session::valid_reference_target(&value) {
                    return Err(crate::expansion::Error::discard("invalid name reference"));
                }
                if standalone && words.is_empty() {
                    // The assignment is already visible in the shell. Retaining
                    // it as a command prefix would incorrectly export it to
                    // substitutions in subsequent operands.
                    session.assign_value(&key, value.into());
                } else {
                    let value = if append {
                        session.prefix_append_case(base, value)
                    } else {
                        value
                    };
                    crate::expansion::prefix_setting(&mut prefix_ifs, &key, &words, session);
                    prefix_arrays.set_scalar(&key, &value);
                    assignments.push((key, value));
                }
            }
        }
    }
    let assignment_only = words.is_empty() && raw.compound.is_none();
    for index in &mut marked {
        *index = words.len() - 1 - *index;
    }
    let mut cmd = PreparedCommand {
        line_sizes: None,
        expanded_subscripts: marked,
        missing_hook: false,
        missing_path: false,
        read_redirect_word: session.prefix_ifs.is_some() && expands_read_redirect(&raw.redirects),
        reusable_words: false,
        literal_has_keywords: false,
        literal_has_braces: false,
        refresh: 0..0,
        deferred_redirects: Vec::new(),
        enclosing_redirect_depth: false,
        resolved: None,
        compound: raw.compound,
        search: lookup::Search::Normal,
        default_path: false,
        words,
        redirects: Vec::new(),
        assignments,
        preapplied_trace_fd: None,
        prefix_arrays,
        empty_status: captured.get().unwrap_or(0),
        environment: if raw.direct_exec {
            external::ChildEnvironment::ReplaceShell
        } else {
            external::ChildEnvironment::Inherit
        },
    };
    if session.xtrace && !cmd.words.is_empty() {
        trace_line(session, last_status, |out| {
            let mut operands = traced_operands.iter().peekable();
            for (i, word) in cmd.words.iter().enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                if let Some((_, source)) = operands.next_if(|(index, _)| *index == i) {
                    out.push_str(source.text());
                } else {
                    out.push_str(&trace_word(word));
                }
            }
        });
    }
    lookup::command_prefix(&mut cmd, session);
    if matches!(
        context,
        CommandContext::Shell | CommandContext::BackgroundJobSpec
    ) && cmd.search != lookup::Search::BuiltinsOnly
        && cmd.words.first().is_some_and(|word| word.starts_with('%'))
    {
        let builtin = if context == CommandContext::BackgroundJobSpec {
            "bg"
        } else {
            "fg"
        };
        cmd.words.insert(0, builtin.into());
        cmd.search = lookup::Search::JobSpec;
        return Ok(cmd);
    }
    // Command words expand at the enclosing level. Redirect operands already
    // belong to the stage for a builtin/function; external redirects retain
    // the enclosing level even if a later open defers the whole list.
    let stage_redirects = context == CommandContext::ForegroundStage
        && !cmd.words.is_empty()
        && raw
            .redirects
            .iter()
            .any(|r| redirection_observable(r, session));
    let builtin_stage = stage_redirects && builtin(&cmd, last_status, session).is_some();
    cmd.enclosing_redirect_depth = stage_redirects && !builtin_stage;
    session.subshell_depth += u32::from(builtin_stage);
    let setup = expand_prepared_redirects(
        &mut cmd,
        raw.redirects,
        session,
        last_status,
        captured,
        assignment_only,
        standalone,
    );
    session.subshell_depth -= u32::from(builtin_stage);
    setup?;
    if assignment_only {
        cmd.assignments.clear();
    }
    Ok(cmd)
}

fn expand_prepared_redirects(
    cmd: &mut PreparedCommand,
    redirects: Vec<Redirect<Word>>,
    session: &mut Session,
    last_status: u8,
    captured: &Cell<Option<u8>>,
    assignment_only: bool,
    standalone: bool,
) -> Result<(), crate::expansion::Error> {
    // A compound's redirect words can fail before an open. Route both
    // through the same failure handler for ERR, errexit and PIPESTATUS.
    if !redirects.is_empty()
        && (cmd.compound.is_some() || super::deferred_redirects(&redirects, session))
    {
        cmd.deferred_redirects = redirects;
    } else if !redirects.is_empty() {
        // A standalone null command expands ordinary output redirects in the shell.
        // Bash isolates the whole redirect list if any redirect replaces stdin.
        let isolated_null = assignment_only && super::isolated_null_redirects(&redirects);
        let child = if assignment_only {
            !standalone || isolated_null
        } else {
            builtin(cmd, last_status, session).is_none()
        };
        if child && redirects.iter().any(|r| redirection_observable(r, session)) {
            cmd.deferred_redirects = redirects;
            return Ok(());
        }
        let mut exp = Expansion::with_assignments(
            session,
            last_status,
            captured,
            if assignment_only {
                &mut cmd.assignments
            } else {
                &mut []
            },
            standalone && assignment_only,
        );
        let result = prepare_redirects(redirects, &mut exp);
        cmd.redirects = result.map_err(|mut e| {
            if child {
                e.child_failure();
            }
            e
        })?;
        cmd.empty_status = if isolated_null {
            0
        } else {
            captured.get().unwrap_or(0)
        };
    }
    Ok(())
}

fn prepare_redirects(
    raw: Vec<Redirect<Word>>,
    exp: &mut Expansion<'_>,
) -> Result<Vec<Redirect>, crate::expansion::Error> {
    let mut redirects = Vec::with_capacity(raw.len());
    for r in raw {
        let (first, second) = prepare_redirect(r, exp)?;
        redirects.push(first);
        if let Some(r) = second {
            redirects.push(r);
        }
    }
    Ok(redirects)
}

pub(super) fn prepare_redirect(
    r: Redirect<Word>,
    exp: &mut Expansion<'_>,
) -> Result<(Redirect, Option<Redirect>), crate::expansion::Error> {
    let word = match (r.target, r.word) {
        (Target::HereDoc { expand: true }, Word::Literal(body)) => {
            if body.contains(['$', '`', '\\']) {
                let mut expanded = String::with_capacity(body.len());
                let plain = super::plain_here_parts(&body, |literal, name| {
                    expanded.push_str(literal);
                    if let Some(name) = name {
                        if super::stage_parameter(name, exp.session) {
                            return false;
                        }
                        if let Some(value) = exp.borrowed_scalar(name) {
                            expanded.push_str(value);
                        } else if let Some(value) = exp.lookup(name) {
                            expanded.push_str(&value);
                        } else if exp.session.nounset {
                            return false;
                        }
                    }
                    true
                });
                if plain {
                    expanded
                } else {
                    exp.subject(
                        crate::parser::here_word(exp.session, &body).map_err(|e| e.message())?,
                    )?
                }
            } else {
                body
            }
        }
        (Target::HereString, word) => {
            let mut text = exp.scalar(word)?;
            text.push('\n');
            text
        }
        (_, Word::Literal(word)) => word,
        (_, word) => exp
            .redirect_path(word)
            .map_err(|e| e.redirect_operand(r.variable.as_deref().or(r.spelling.as_deref())))?,
    };
    let mut word = word;
    let both =
        r.target == Target::OutputWord && word != "-" && !word.bytes().all(|b| b.is_ascii_digit());
    let mut target = match r.target {
        Target::OutputWord if both => Target::Write,
        Target::MoveWord | Target::OutputWord => Target::Duplicate,
        target => target,
    };
    if r.target == Target::MoveWord && word.is_empty() {
        word.push('-');
    }
    let mut moved = None;
    if target == Target::Duplicate && word != "-" {
        let fd = word
            .parse::<RawFd>()
            .ok()
            .filter(|_| word.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(|| {
                let (label, reason) = if r.target == Target::MoveWord
                    || !word.is_empty() && !word.bytes().all(|b| b.is_ascii_digit())
                {
                    (word.clone(), "ambiguous redirect")
                } else if word.is_empty() {
                    ("\"\"".into(), "Bad file descriptor")
                } else if r.target == Target::OutputWord {
                    (word.clone(), "Bad file descriptor")
                } else {
                    (r.fd.to_string(), "Bad file descriptor")
                };
                let label = if reason == "ambiguous redirect" {
                    r.variable
                        .as_deref()
                        .or(r.spelling.as_deref())
                        .unwrap_or(&label)
                } else {
                    &label
                };
                crate::expansion::Error::from(reason).in_expression(label)
            })?;
        if r.target == Target::MoveWord && (r.variable.is_some() || fd != r.fd) {
            moved = Some(fd);
        }
    }
    if target == Target::Write && exp.session.noclobber {
        target = Target::NoClobber;
    }
    let first = Redirect {
        line: r.line,
        variable: r.variable,
        spelling: r.spelling,
        fd: r.fd,
        target,
        word,
    };
    let second = if both {
        Some(Redirect {
            line: r.line,
            variable: None,
            spelling: None,
            fd: 2,
            target: Target::Duplicate,
            word: "1".into(),
        })
    } else {
        moved.map(|fd| Redirect {
            line: r.line,
            variable: None,
            spelling: None,
            fd,
            target: Target::CloseMoved,
            word: String::new(),
        })
    };
    Ok((first, second))
}
