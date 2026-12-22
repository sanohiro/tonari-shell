use crate::arithmetic::{self, Variables};
use crate::parser::{Statement, Word};
use crate::{Session, execute};
use std::cell::Cell;

#[derive(Debug)]
enum Recovery {
    Control(crate::Flow),
    Command,
    Input,
    ArithmeticWord,
    Line,
    Exit,
}

#[derive(Debug)]
pub struct Error {
    message: std::borrow::Cow<'static, str>,
    recovery: Recovery,
    variable_diagnostic: bool,
    pub status: u8,
}

impl Error {
    pub(crate) fn redirect_operand(self, label: Option<&str>) -> Self {
        if self.message == "ambiguous redirect"
            && let Some(label) = label
        {
            return self.in_expression(label);
        }
        self
    }

    pub(crate) fn in_expression(mut self, text: &str) -> Self {
        self.message = format!("{text}: {}", self.message).into();
        self
    }

    pub fn fatal(message: impl Into<std::borrow::Cow<'static, str>>, status: u8) -> Self {
        Self {
            message: message.into(),
            variable_diagnostic: false,
            recovery: Recovery::Exit,
            status,
        }
    }

    pub fn discard(message: impl Into<std::borrow::Cow<'static, str>>) -> Self {
        Self {
            message: message.into(),
            variable_diagnostic: false,
            recovery: Recovery::Input,
            status: 1,
        }
    }

    pub fn discard_line(message: &'static str) -> Self {
        Self {
            message: message.into(),
            variable_diagnostic: false,
            recovery: Recovery::Line,
            status: 1,
        }
    }

    pub(crate) fn arithmetic_word(message: &'static str, session: &Session) -> Self {
        Self {
            recovery: Recovery::ArithmeticWord,
            status: if session.posix && !session.interactive && session.command_string {
                127
            } else {
                1
            },
            ..Self::discard(message)
        }
    }

    pub fn readonly(name: &str) -> Self {
        Self::discard(format!("{name}: readonly variable"))
    }

    pub(crate) fn control(flow: crate::Flow) -> Self {
        Self {
            message: "".into(),
            status: match flow {
                crate::Flow::Unwind(n)
                | crate::Flow::NextInput(n)
                | crate::Flow::Discard(n)
                | crate::Flow::Exit(n)
                | crate::Flow::Break(_, n) => n,
                _ => 0,
            },
            variable_diagnostic: false,
            recovery: Recovery::Control(flow),
        }
    }

    pub(crate) fn variable_diagnostic(mut self) -> Self {
        self.variable_diagnostic = true;
        self
    }

    pub(crate) fn report_arithmetic(&self, context: &str) {
        self.report(if self.variable_diagnostic {
            ""
        } else {
            context
        });
    }

    pub(crate) fn report(&self, context: &str) {
        if !matches!(self.recovery, Recovery::Control(_)) {
            diagnostic!("{context}{self}");
        }
    }

    pub fn child_failure(&mut self) {
        self.recovery = Recovery::Command;
    }

    pub fn flow(&self, session: &Session) -> crate::Flow {
        match self.recovery {
            Recovery::Control(flow) => flow,
            Recovery::Input
                if session.posix && !session.interactive && session.shopt.compat > 43 =>
            {
                crate::Flow::Exit(self.status)
            }
            Recovery::ArithmeticWord if session.posix && !session.interactive => {
                if session.traps.in_exit_action() {
                    // Abort the rest of EXIT cleanup without replacing the saved status.
                    crate::Flow::Unwind(self.status)
                } else {
                    crate::Flow::Exit(self.status)
                }
            }
            Recovery::ArithmeticWord => crate::input::discard_input(session, self.status),
            Recovery::Line | Recovery::Input => crate::Flow::Discard(self.status),
            Recovery::Exit if session.traps.in_exit_action() && !session.interactive => {
                crate::Flow::Unwind(self.status)
            }
            Recovery::Exit if !session.interactive => crate::Flow::Exit(self.status),
            Recovery::Exit => crate::Flow::Discard(self.status),
            _ => crate::Flow::Continue(self.status),
        }
    }
}

impl From<&'static str> for Error {
    fn from(message: &'static str) -> Self {
        Self {
            message: message.into(),
            variable_diagnostic: false,
            recovery: Recovery::Command,
            status: 1,
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.message.fmt(f)
    }
}

impl std::error::Error for Error {}

pub(crate) enum AssignmentElement {
    Index(String, i64),
    Key(String, String),
}

impl AssignmentElement {
    // An expression can fail before it selects an element. Keep that error
    // distinct from an empty key, whole array, or out-of-range relative index.
    pub(crate) fn stored(
        base: &str,
        expr: &str,
        vars: &mut dyn arithmetic::Variables,
    ) -> Result<Option<Self>, &'static str> {
        if matches!(expr, "@" | "*") {
            return Ok(None);
        }
        if vars.is_associative(base) {
            let key = match arithmetic::data_key(expr, vars) {
                Ok(key) => key,
                Err("bad array subscript") => return Ok(None),
                Err(error) => return Err(error),
            };
            Ok(Some(Self::Key(base.to_owned(), key)))
        } else {
            let n = arithmetic::data_index(expr, vars)?;
            Ok(vars
                .session()
                .relative_index(base, n)
                .ok()
                .map(|index| Self::Index(base.to_owned(), index)))
        }
    }

    pub(crate) fn append_text(&self, session: &mut Session, suffix: &str) -> bool {
        use crate::session::array::Element;
        match self {
            Self::Index(base, index) => {
                session.append_element_text(base, Element::Indexed(*index), suffix)
            }
            Self::Key(base, key) => session.append_element_text(base, Element::Key(key), suffix),
        }
    }

    pub(crate) fn store(&self, session: &mut Session, value: String) -> Result<(), &'static str> {
        match self {
            Self::Key(base, key) => session.assign_key(base, key.clone(), value),
            Self::Index(base, index) => {
                session.assign_element(base, *index, value);
                Ok(())
            }
        }
    }

    pub(crate) fn value(&self, session: &Session) -> Option<String> {
        match self {
            Self::Index(base, index) => session.element(base, *index),
            Self::Key(base, key) => session.assoc_value(base, key).map(str::to_owned),
        }
    }
}

// The named IFS is visible to later operands in either case. GNU Bash
// updates the implicit separator only for a shell function or enabled builtin.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum PrefixIfs {
    #[default]
    Unaffected,
    Caller,
    Command,
}

#[derive(Default)]
pub(crate) struct PrefixSettings {
    separator: PrefixIfs,
    time_locale: bool,
}

// A builtin or function activates special-variable handlers as each prefix
// is accepted. An external command still expands the RHS with the caller's
// separator and can inspect its existing hash before PATH takes effect.
pub(crate) fn prefix_setting(
    ifs: &mut PrefixSettings,
    key: &str,
    words: &[String],
    session: &mut Session,
) {
    if matches!(key, "IFS" | "PATH" | "LANG" | "LC_ALL" | "LC_TIME") {
        let shell_command = words.first().is_none_or(|name| {
            session.functions.contains_key(name)
                || crate::execute::builtin_names().contains(&name.as_str())
                    && !session.disabled_builtins.contains(name)
        });
        if Session::time_locale_variable(key) {
            ifs.time_locale = shell_command;
            return;
        }
        if key == "IFS" {
            ifs.separator = if shell_command {
                PrefixIfs::Command
            } else {
                PrefixIfs::Caller
            };
            return;
        }
        if shell_command {
            session.hashes.clear();
        }
    }
    if session.is_nameref("IFS")
        && session.reference_name("IFS").is_ok_and(|target| {
            crate::session::array::subscript(&target).map_or(target.as_ref(), |(base, _)| base)
                == key
        })
    {
        ifs.separator = PrefixIfs::Caller;
    }
}

pub struct Expansion<'a> {
    pub session: &'a mut Session,
    assignments: &'a mut [(String, String)],
    persistent: bool,
    pub(crate) braceexpand: bool,
    outer_prefix: Option<(&'a mut crate::session::Bindings, &'a mut PrefixSettings)>,
    initial: u8,
    captured: &'a Cell<Option<u8>>,
}

impl<'a> Expansion<'a> {
    pub fn new(session: &'a mut Session, initial: u8, captured: &'a Cell<Option<u8>>) -> Self {
        Self::with_assignments(session, initial, captured, &mut [], false)
    }

    pub fn with_assignments(
        session: &'a mut Session,
        initial: u8,
        captured: &'a Cell<Option<u8>>,
        assignments: &'a mut [(String, String)],
        persistent: bool,
    ) -> Self {
        Self {
            braceexpand: session.shopt.braceexpand,
            session,
            assignments,
            persistent,
            outer_prefix: None,
            initial,
            captured,
        }
    }

    pub(crate) fn with_staged_bindings<T>(
        &mut self,
        arrays: &mut crate::session::array::PrefixArrays,
        ifs: &mut PrefixSettings,
        expand: impl FnOnce(&mut Expansion<'_>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        if self.assignments.is_empty() || self.persistent {
            return expand(self);
        }
        let inherited = self.session.prefix_ifs.clone();
        match ifs.separator {
            PrefixIfs::Caller if inherited.is_none() => {
                self.session.prefix_ifs = Some(self.session.ifs().as_ref().into());
            }
            PrefixIfs::Command => self.session.prefix_ifs = None,
            _ => {}
        }
        let mut saved = self.session.stage_prefix(self.assignments, ifs.time_locale);
        arrays.install(self.session);
        let mut visible = Expansion::new(self.session, self.initial, self.captured);
        visible.outer_prefix = Some((&mut saved, ifs));
        let result = expand(&mut visible);
        if result.is_ok() {
            arrays.collect(self.session, self.assignments);
        }
        self.session.finish_staging(saved);
        if ifs.separator != PrefixIfs::Unaffected {
            self.session.prefix_ifs = inherited;
        }
        result
    }

    fn prefix_word_operand(
        &self,
        name: &str,
        numeric: bool,
        arrays: &crate::session::array::PrefixArrays,
        references: &mut Vec<(String, String)>,
        reads_prefix: &mut bool,
    ) -> bool {
        if !crate::word::is_identifier(name) || !Session::plain_prefix_operand(name) {
            return false;
        }
        let value = if self.session.is_nameref(name) {
            if self.shadows(name) {
                return false;
            }
            let Some(target) = self
                .session
                .scalar_reference_target_if(name, |n| !self.shadows(n))
            else {
                return false;
            };
            if !Session::plain_prefix_operand(target) {
                return false;
            }
            let Some(value) = arrays
                .scalar(target)
                .unwrap_or_else(|| self.temporary_scalar(target))
            else {
                return false;
            };
            references.push((name.to_owned(), value.to_owned()));
            value
        } else if let Some(element) = arrays.scalar(name) {
            let Some(value) = element else {
                return false;
            };
            value
        } else if let Some(value) = self.temporary_scalar(name) {
            value
        } else {
            return self.session.plain_parent_operand(name, numeric);
        };
        *reads_prefix = true;
        !numeric || Session::plain_arithmetic_leaf(Some(value))
    }

    // When an expression touches only ordinary parent scalars, pending prefixes
    // cannot affect its reads or stores. A write involving staged bindings still
    // needs their complete typed frame; a read may project simple namerefs.
    pub(crate) fn prefix_scalar_word(
        &mut self,
        word: Word,
        arrays: &mut crate::session::array::PrefixArrays,
        ifs: &mut PrefixSettings,
    ) -> Result<String, Error> {
        if self.assignments.is_empty() || self.persistent {
            return self.scalar(word);
        }
        let mut references = Vec::new();
        let mut reads_prefix = false;
        let mut writes = false;
        let mut operand = |name: &str, numeric| {
            self.prefix_word_operand(name, numeric, arrays, &mut references, &mut reads_prefix)
        };
        let simple = if let Word::Expanded(parts) = &word {
            parts.iter().all(|part| match part {
                crate::word::Part::Text(_)
                | crate::word::Part::Pattern(_)
                | crate::word::Part::Unquoted(_) => true,
                crate::word::Part::Parameter { name, .. }
                | crate::word::Part::BraceParameter(name) => operand(name, false),
                crate::word::Part::Arithmetic { expression, .. } => arithmetic::scalar_expression(
                    expression,
                    |name| operand(name, true),
                    || {
                        writes = true;
                        true
                    },
                ),
                _ => false,
            })
        } else {
            false
        };
        if !simple || writes && reads_prefix {
            return self.with_staged_bindings(arrays, ifs, |view| view.scalar(word));
        }
        if !reads_prefix {
            return Expansion::new(self.session, self.initial, self.captured).scalar(word);
        }
        if references.is_empty() {
            return self.scalar(word);
        }
        let saved = self.session.stage_prefix(&references, false);
        let result = self.scalar(word);
        self.session.finish_staging(saved);
        result
    }

    pub(crate) fn variable_names(&mut self, prefix: &str) -> Vec<String> {
        // A pending assignment supplies a value but does not declare a shell
        // name. Current-shell substitutions may have changed these bindings.
        if let Some((saved, _)) = &mut self.outer_prefix {
            self.session.exchange_prefix(saved);
            let names = self.session.parameter_names(prefix);
            self.session.exchange_prefix(saved);
            names
        } else {
            self.session.parameter_names(prefix)
        }
    }

    pub(crate) fn borrowed_scalar(&self, name: &str) -> Option<&str> {
        if !crate::word::is_identifier(name) {
            return None;
        }
        self.assignments
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, value)| value.as_str())
            .or_else(|| {
                if self.assignments.is_empty() {
                    self.session.referenced_scalar(name)
                } else {
                    self.session.stored_scalar(name)
                }
            })
    }

    pub fn lookup(&self, name: &str) -> Option<String> {
        if !self.persistent && !self.assignments.is_empty() {
            // A temporary scalar has a single element at index zero even
            // when it shadows an array. All-element reads use this key list.
            if let Some(base) = name.strip_prefix(crate::word::ARRAY_INDEXES_PREFIX)
                && self.shadows(base)
            {
                return Some("0".into());
            }
            if let Some((base, index)) = crate::session::array::subscript(name)
                && self.shadows(base)
            {
                return match index {
                    "0" | "-1" => self.lookup(base),
                    _ => None,
                };
            }
        }
        self.assignments
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.clone())
            .or_else(|| execute::parameter(self.session, self.status(), name))
    }

    pub(crate) fn ifs_separator(&self) -> std::borrow::Cow<'_, str> {
        let ifs = self.session.ifs();
        let end = ifs.chars().next().map_or(0, char::len_utf8);
        match ifs {
            std::borrow::Cow::Borrowed(value) => (&value[..end]).into(),
            std::borrow::Cow::Owned(mut value) => {
                value.truncate(end);
                value.into()
            }
        }
    }

    pub(crate) fn staging_ifs(&self) -> bool {
        self.session.prefix_ifs.is_some()
            || self
                .outer_prefix
                .as_ref()
                .is_some_and(|(_, ifs)| ifs.separator != PrefixIfs::Unaffected)
    }

    pub(crate) fn has_pending_assignments(&self) -> bool {
        !self.assignments.is_empty()
    }

    pub(crate) fn temporary_scalar(&self, name: &str) -> Option<&str> {
        if self.persistent {
            return None;
        }
        self.assignments
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub(super) fn shadows(&self, name: &str) -> bool {
        self.assignments.iter().any(|(key, _)| key == name)
    }

    pub fn assign(&mut self, name: &str, text: &str) {
        if let Some((_, v)) = self.assignments.iter_mut().rev().find(|(k, _)| k == name) {
            v.clear();
            v.push_str(text);
            if !self.persistent {
                return;
            }
        }
        self.session.assign(name, text);
    }

    pub fn missing(&self, name: &str, message: &str) -> Error {
        Error::fatal(
            format!("{name}: {message}"),
            if self.session.command_string && !self.session.interactive {
                127
            } else {
                1
            },
        )
    }

    pub(crate) fn assignment_element(
        &mut self,
        name: &str,
    ) -> Result<Option<AssignmentElement>, Error> {
        let resolved = self.session.reference_name(name)?;
        let Some((base, expr)) = crate::session::array::subscript(&resolved) else {
            return Ok(None);
        };
        if matches!(expr, "@" | "*") {
            return Ok(None);
        }
        let bad_index = || {
            diagnostic!("{base}: bad array subscript");
            Error::discard(format!("{resolved}: bad array subscript"))
        };
        if name != resolved && !name.contains('[') {
            let element = AssignmentElement::stored(base, expr, self)?.ok_or_else(bad_index)?;
            return Ok(Some(element));
        }
        Ok(Some(if self.session.is_associative(base) {
            let key = self.expanded_key(expr)?;
            if key.is_empty() {
                return Err(bad_index());
            }
            AssignmentElement::Key(base.to_owned(), key)
        } else {
            let n = self.arithmetic(expr)?;
            let index = self
                .session
                .relative_index(base, n)
                .map_err(|_| bad_index())?;
            AssignmentElement::Index(base.to_owned(), index)
        }))
    }

    pub(crate) fn assign_parameter(
        &mut self,
        name: &str,
        element: Option<AssignmentElement>,
        mut value: String,
    ) -> Result<String, Error> {
        let resolved;
        let base = match &element {
            Some(AssignmentElement::Index(base, _) | AssignmentElement::Key(base, _)) => {
                base.as_str()
            }
            None if crate::parser::is_identifier(name) => {
                resolved = self.session.reference_name(name)?;
                resolved.as_ref()
            }
            None => {
                return Err(Error::discard(format!(
                    "${name}: cannot assign in this way"
                )));
            }
        };
        if self.session.readonly(base) {
            return Err(Error::readonly(base));
        }
        let (integer, changes_case) = self.session.assignment_attributes(base);
        if integer && (element.is_some() || !self.session.live_text_setter(base)) {
            value = self.arithmetic_value(&value)?.to_string();
        }
        if let Some(element) = &element {
            element.store(self.session, value.clone())?;
        } else {
            self.assign(base, &value);
        }
        if changes_case {
            value = element
                .as_ref()
                .map_or_else(|| self.lookup(base), |e| e.value(self.session))
                .unwrap_or_default();
        }
        Ok(value)
    }

    fn check_substitution_interrupt(&self) -> Result<(), Error> {
        if self.session.jobs.foreground_interrupted {
            return Err(Error::control(crate::Flow::Unwind(
                crate::traps::signal_status(libc::SIGINT),
            )));
        }
        Ok(())
    }

    pub fn process(&mut self, body: Vec<Statement>, input: bool) -> Result<String, Error> {
        self.check_substitution_interrupt()?;
        let saved = self.outer_prefix.as_ref().map(|(bindings, _)| &**bindings);
        let status = self.captured.get().unwrap_or(self.initial);
        Ok(self.session.prefix_substitution(saved, |session| {
            crate::execute::process_substitution::launch(
                session,
                body,
                input,
                status,
                self.assignments,
            )
        })?)
    }

    pub fn current_capture(&mut self, body: &[Statement], reply: bool) -> Result<String, Error> {
        self.check_substitution_interrupt()?;
        let last = self.status();
        // Current-shell substitution operates in the caller even while a later
        // command-prefix operand is being expanded. Preserve its caller writes.
        let result = if let Some((saved, ifs)) = &mut self.outer_prefix {
            let staged = self.session.prefix_ifs.clone();
            if ifs.separator != PrefixIfs::Unaffected && staged.is_none() {
                self.session.prefix_ifs = Some(self.session.ifs().as_ref().into());
            }
            self.session.exchange_prefix(saved);
            let reference = (ifs.separator != PrefixIfs::Unaffected
                && self.session.is_nameref("IFS"))
            .then(|| self.session.scalar_setting("IFS").map(|v| v.into_owned()));
            let result = crate::subshell::current_substitution(self.session, body, last, reply);
            if reference
                .is_some_and(|v| v.as_deref() != self.session.scalar_setting("IFS").as_deref())
            {
                self.session.prefix_ifs = None;
            }
            // A write/unset of the caller's IFS clears the saved separator.
            // Keep that write for the rest of this word and later operands.
            if ifs.separator != PrefixIfs::Unaffected && self.session.prefix_ifs.is_none() {
                ifs.separator = PrefixIfs::Caller;
                self.session.prefix_ifs = Some(self.session.ifs().as_ref().into());
            } else if ifs.separator != PrefixIfs::Unaffected {
                self.session.prefix_ifs = staged;
            }
            self.session.exchange_prefix(saved);
            result
        } else {
            crate::subshell::current_substitution(self.session, body, last, reply)
        };
        let (text, status) = result?;
        self.captured.set(Some(status));
        Ok(text)
    }

    pub(crate) fn capture_substitution(
        &mut self,
        body: &crate::parser::SubstitutionBody,
    ) -> Result<String, Error> {
        let interrupted = crate::traps::signal_status(libc::SIGINT);
        self.check_substitution_interrupt()?;
        let _prompt = body.prompt_scope();
        let script = body.backquote_script(self.session);
        let program = if script.is_some() {
            None
        } else {
            match body.resolve(self.session) {
                Ok(program) => Some(program),
                Err(error) => {
                    error.report("command substitution: ");
                    self.captured.set(Some(2));
                    return Ok(String::new());
                }
            }
        };
        let status = self.captured.get().unwrap_or(self.initial);
        let bindings = (!self.assignments.is_empty()).then(|| self.session.bind(self.assignments));
        let saved = self.outer_prefix.as_ref().map(|(bindings, _)| &**bindings);
        let result = self.session.prefix_substitution(saved, |session| {
            crate::subshell::capture_input(
                session,
                program.as_deref().unwrap_or_default(),
                status,
                script,
                program
                    .as_ref()
                    .and_then(|program| body.capture_line(program)),
            )
        });
        if let Some(bindings) = bindings {
            self.session.restore(bindings);
        }
        let (value, status) = result?;
        if crate::traps::terminating_signal() == Some(libc::SIGINT) {
            return Err(Error::control(crate::Flow::Exit(interrupted)));
        }
        if let Some(signal) = crate::traps::ending_signal() {
            // The command must not run with the partial value.
            let code = crate::traps::signal_status(signal);
            return Err(Error::control(crate::Flow::Unwind(code)));
        }
        if self.session.interactive && crate::interrupted() {
            // A standalone assignment retains the bytes already captured.
            // An interrupted command word must never be passed to its utility.
            if !self.persistent || self.session.jobs.foreground_interrupted {
                return Err(Error::control(crate::Flow::Unwind(interrupted)));
            }
            self.session.jobs.foreground_interrupted = true;
        }
        self.captured.set(Some(status));
        Ok(value)
    }

    pub fn status(&self) -> u8 {
        if self.session.posix {
            self.initial
        } else {
            self.captured.get().unwrap_or(self.initial)
        }
    }

    pub(crate) fn assign_array(
        &mut self,
        key: &str,
        append: bool,
        parts: crate::parser::ArrayItems<Word>,
    ) -> Result<(), Error> {
        let target = self
            .session
            .reference_name(key)
            .map_err(|e| Error::from(e).in_expression(key))?;
        if self.session.readonly(&target) {
            return Err(Error::readonly(key));
        }
        let associative = self.session.is_associative(key);
        let error = if associative && append {
            // Each completed entry is visible to the next key and value.
            let target = target.into_owned();
            self.session.begin_assoc_append(&target);
            self.associative_items(parts, false, |env, key, value, concat| {
                env.session
                    .append_assoc_item(&target, key, value, concat)
                    .map_err(Error::discard_line)
            })?
        } else {
            let items = self.array_items(parts, associative, false)?;
            let error = items.initializer_error();
            self.session
                .assign_expanded_array(key, append, items)
                .map_err(Error::discard_line)?;
            error
        };
        error.map_or(Ok(()), |message| Err(Error::discard(message)))
    }

    pub fn array_items(
        &mut self,
        parts: crate::parser::ArrayItems<Word>,
        associative: bool,
        declaration_operand: bool,
    ) -> Result<crate::session::array::ArrayItems, Error> {
        use crate::session::array::{ArrayItems, Index};
        if associative {
            let mut items = Vec::new();
            let error =
                self.associative_items(parts, declaration_operand, |_, key, value, append| {
                    items.push((key, value, append));
                    Ok(())
                })?;
            return Ok(ArrayItems::Associative(items, error));
        }
        let mut items = Vec::with_capacity(parts.words.len());
        for item in parts.indexed_words() {
            let (index, word) = item?;
            if let Some(crate::parser::Subscript { index, append }) = index {
                // Shell expansions in a subscript precede its RHS, but arithmetic
                // in the resulting text runs when the initialized array is written.
                let index = if index.contains(['$', '`', '"', '\'', '\\']) {
                    let word = crate::parser::with_subscript_aliases(self.session, &index, || {
                        crate::parser::initializer_index_word(&index)
                    })
                    .map_err(|e| e.message())?;
                    self.scalar(word)?
                } else {
                    index
                };
                let index = Index::new(index);
                items.push((
                    Some(crate::parser::Subscript { index, append }),
                    self.scalar(word)?,
                ));
            } else if let Word::Literal(text) = word {
                if !self.session.noglob {
                    self.session.refresh_referenced_globignore();
                }
                items.push((None, text));
            } else {
                items.extend(self.fields(word)?.into_iter().map(|s| (None, s)));
            }
        }
        Ok(ArrayItems::Indexed(items))
    }

    pub(crate) fn associative_items(
        &mut self,
        mut parts: crate::parser::ArrayItems<Word>,
        declaration_operand: bool,
        mut put: impl FnMut(&mut Self, String, String, bool) -> Result<(), Error>,
    ) -> Result<Option<&'static str>, Error> {
        let pairs = parts.words.starts_with_pair();
        if pairs {
            let mut sources = parts.take_pair_sources().into_iter().peekable();
            let mut words = parts.words.entries().enumerate().map(|(i, (_, word))| {
                let source = sources
                    .next_if(|(position, _)| *position == i)
                    .map(|(_, s)| s);
                (word, source)
            });
            let expand = |env: &mut Self,
                          (word, source): (Word, Option<std::rc::Rc<str>>),
                          assignment_value| {
                let word = if let Some(source) = source {
                    crate::parser::with_subscript_aliases(env.session, &source, || {
                        crate::parser::associative_pair_word(&source, assignment_value)
                    })
                    .map_err(|e| e.message())?
                } else {
                    word
                };
                env.scalar(word)
            };

            while let Some(key) = words.next() {
                let key = expand(self, key, false)?;
                let next = words.next();
                // A declaration expands its operands before the builtin runs.
                // A direct assignment expands a value only after a valid key.
                if key.is_empty() && !declaration_operand {
                    diagnostic!("bad array subscript");
                    continue;
                }
                let value = next
                    .map(|word| expand(self, word, !declaration_operand))
                    .transpose()?
                    .unwrap_or_default();
                if key.is_empty() {
                    diagnostic!("bad array subscript");
                } else {
                    put(self, key, value, false)?;
                }
            }
            return Ok(None);
        }
        let mut error = None;
        for (index, word) in parts.words.entries() {
            let Some(index) = index else {
                error = Some("missing associative array subscript");
                break;
            };
            let key = self.expanded_key(&index.index)?;
            let value = self.scalar(word)?;
            if key.is_empty() {
                error = Some("bad array subscript");
                break;
            }
            put(self, key, value, index.append)?;
        }
        Ok(error)
    }

    pub(crate) fn expanded_key(&mut self, source: &str) -> Result<String, Error> {
        if let Some(rest) = source.strip_prefix("~/")
            && !rest.contains(['$', '`', '"', '\'', '\\'])
            && let Some(mut home) = self.lookup("HOME")
        {
            if !self.session.posix || !home.ends_with('/') {
                home.push('/');
            }
            home.push_str(rest);
            return Ok(home);
        }
        if let Some((prefix, name)) = source.split_once('$')
            && !prefix.starts_with('~')
            && prefix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            && let Some(value) = self.borrowed_scalar(name)
        {
            return Ok([prefix, value].concat());
        }
        if source.starts_with('~') || source.contains(['$', '`', '"', '\'', '\\']) {
            let word = crate::parser::with_subscript_aliases(self.session, source, || {
                crate::parser::subscript_word(source, true)
            })
            .map_err(|e| e.message())?;
            self.scalar(word)
        } else {
            Ok(source.to_owned())
        }
    }

    pub fn key(&mut self, source: &str) -> Result<String, Error> {
        let key = self.expanded_key(source)?;
        if key.is_empty() {
            return Err("bad array subscript".into());
        }
        Ok(key)
    }

    pub fn arithmetic(&mut self, expression: &str) -> Result<i64, Error> {
        let text = self.arithmetic_text(expression)?;
        if matches!(text, std::borrow::Cow::Owned(_)) {
            arithmetic::expanded_keys(&text, expression.contains('['), self)
                .map_err(|e| e.error(&text, self.session, true))
        } else {
            self.arithmetic_value(&text)
        }
    }

    /// Operands that already went through shell expansion must only be parsed as arithmetic.
    pub(crate) fn arithmetic_value(&mut self, text: &str) -> Result<i64, Error> {
        arithmetic::with_variables(text, self).map_err(|e| e.error(text, self.session, true))
    }

    pub(crate) fn arithmetic_text<'s>(
        &mut self,
        expression: &'s str,
    ) -> Result<std::borrow::Cow<'s, str>, Error> {
        self.arithmetic_text_with(expression, |_| {})
    }

    pub(crate) fn arithmetic_text_with<'s>(
        &mut self,
        expression: &'s str,
        parsed: impl FnOnce(&Word),
    ) -> Result<std::borrow::Cow<'s, str>, Error> {
        if expression.contains(['$', '`', '"', '\\', '\'']) {
            let text = if expression.contains('[') {
                let (keys, tail) =
                    crate::parser::with_subscript_aliases(self.session, expression, || {
                        crate::parser::arithmetic_segments(
                            expression,
                            self.session,
                            self.session.shopt.compat <= 51,
                        )
                    })
                    .map_err(|e| e.message())?;
                if keys.is_empty() {
                    self.scalar(tail)?
                } else {
                    let mut source = String::with_capacity(expression.len());
                    for (prefix, key) in keys {
                        source.push_str(&self.scalar(prefix)?);
                        let key = self.scalar(key)?;
                        if key.starts_with('~')
                            || key.contains(['[', ']', '\\', '\'', '"', '$', '`'])
                        {
                            source.push_str(&crate::word::quote::single_quote(&key));
                        } else {
                            source.push_str(&key);
                        }
                    }
                    source.push_str(&self.scalar(tail)?);
                    source
                }
            } else {
                let word = crate::parser::with_subscript_aliases(self.session, expression, || {
                    crate::parser::arithmetic_word(expression)
                })
                .map_err(|e| e.message())?;
                parsed(&word);
                self.scalar(word)?
            };
            Ok(text.into())
        } else {
            Ok(expression.into())
        }
    }

    pub(crate) fn redirect_path(&mut self, word: Word) -> Result<String, Error> {
        if self.session.posix && !self.session.interactive {
            return self.scalar(word);
        }
        let mut fields = self.fields(word)?.into_iter();
        let path = fields.next().ok_or("ambiguous redirect")?;
        if fields.next().is_some() {
            return Err("ambiguous redirect".into());
        }
        Ok(path)
    }

    pub fn fields(&mut self, word: Word) -> Result<Vec<String>, Error> {
        self.fields_with_glob(word, !self.session.noglob)
    }

    pub fn fields_with_glob(&mut self, word: Word, glob: bool) -> Result<Vec<String>, Error> {
        let mut fields = Vec::new();
        self.append_fields_with_glob(word, glob, &mut fields)?;
        Ok(fields)
    }

    pub fn append_fields(&mut self, word: Word, fields: &mut Vec<String>) -> Result<(), Error> {
        self.append_fields_with_glob(word, !self.session.noglob, fields)
    }

    fn append_fields_with_glob(
        &mut self,
        word: Word,
        glob: bool,
        fields: &mut Vec<String>,
    ) -> Result<(), Error> {
        let declaration = matches!(word, Word::Declaration(_));
        if self.braceexpand
            && let Word::Expanded(parts) | Word::Declaration(parts) = &word
            && parts.iter().any(|p| {
                matches!(
                    p,
                    crate::word::Part::Brace("{") | crate::word::Part::Range(_)
                )
            })
            && let Word::Expanded(parts) | Word::Declaration(parts) = word
        {
            return crate::word::brace::append_fields(
                declaration,
                parts.into_iter().collect(),
                self,
                glob,
                fields,
            );
        }
        self.append_resolved_fields(word, glob, fields)
    }

    fn field_ifs(&self) -> Option<std::borrow::Cow<'_, str>> {
        self.session
            .prefix_ifs
            .as_deref()
            .or_else(|| self.borrowed_scalar("IFS"))
            .map(Into::into)
            .or_else(|| {
                // Bash's splitter uses a variable binding, not a
                // subscript expression evaluated once per field.
                if self.session.is_nameref("IFS")
                    && self
                        .session
                        .scalar_reference_target_if("IFS", |_| true)
                        .is_none()
                {
                    return None;
                }
                self.lookup("IFS").map(Into::into)
            })
    }

    pub(crate) fn append_resolved_fields(
        &mut self,
        mut word: Word,
        glob: bool,
        fields: &mut Vec<String>,
    ) -> Result<(), Error> {
        if !self.has_pending_assignments()
            && let Word::Expanded(parts) = &word
        {
            match parts.as_slice() {
                [crate::word::Part::Parameter { name, quoted: true }]
                    if let Some(value) = self.borrowed_scalar(name) =>
                {
                    fields.push(value.to_owned());
                    if glob {
                        self.session.refresh_referenced_globignore();
                    }
                    return Ok(());
                }
                [crate::word::Part::Arithmetic { expression, quoted }] => {
                    crate::parser::check_expansion_stack()
                        .map_err(|e| Error::discard(e.message()))?;
                    let value = expression.expand(self)?.to_string();
                    if glob {
                        self.session.refresh_referenced_globignore();
                    }
                    // Read IFS after evaluation, which can itself assign IFS.
                    let ifs = if *quoted { None } else { self.field_ifs() };
                    if ifs
                        .as_deref()
                        .is_some_and(|s| s.bytes().any(|b| b == b'-' || b.is_ascii_digit()))
                    {
                        return Word::Expanded(vec![crate::word::Part::Unquoted(value)].into())
                            .append_fields(
                                &|name| self.lookup(name),
                                self.session.positional.as_slice(),
                                || ifs,
                                glob.then_some(&self.session.shopt.glob),
                                fields,
                            );
                    }
                    fields.push(value);
                    return Ok(());
                }
                [crate::word::Part::Substitution { body, quoted: true }] => {
                    crate::parser::check_expansion_stack()
                        .map_err(|e| Error::discard(e.message()))?;
                    let text = self.capture_substitution(body)?;
                    fields.push(text);
                    if glob {
                        self.session.refresh_referenced_globignore();
                    }
                    return Ok(());
                }
                _ => {}
            }
        }
        word.resolve(self)?;
        if !self.has_pending_assignments()
            && let Word::Expanded(parts) = &mut word
            && let [crate::word::Part::Parameter { name, quoted }] = parts.as_slice()
            && let Some((base, at, keys)) = crate::word::array_elements_name(name)
        {
            let quoted = *quoted;
            if quoted && at && self.session.append_array_fields(base, keys, fields) {
                return Ok(());
            }
            if !quoted && self.session.is_associative(base) {
                // Feed the stored elements to ordinary IFS splitting and globbing.
                let mut values = Vec::new();
                if self.session.append_array_fields(base, keys, &mut values) {
                    parts.as_mut_slice()[0] = crate::word::Part::Elements { values, at, quoted };
                }
            }
        }
        if glob {
            self.session.refresh_referenced_globignore();
        }
        word.append_fields(
            &|name| self.lookup(name),
            self.session.positional.as_slice(),
            || self.field_ifs(),
            glob.then_some(&self.session.shopt.glob),
            fields,
        )
    }

    pub fn scalar(&mut self, word: Word) -> Result<String, Error> {
        self.scalar_with(word, false)
    }

    /// Expand a case subject, a conditional operand or a here-document body.
    /// Bash joins a modified `@` list with a space there, as it does a plain one.
    pub(crate) fn subject(&mut self, word: Word) -> Result<String, Error> {
        self.scalar_with(word, true)
    }

    fn scalar_with(&mut self, mut word: Word, spaced: bool) -> Result<String, Error> {
        if let Word::Expanded(parts) = &word {
            let parts = match parts.as_slice() {
                [crate::word::Part::Text(prefix), tail @ ..] if prefix.is_empty() => tail,
                parts => parts,
            };
            if let [crate::word::Part::Parameter { name, quoted: true }] = parts
                && let Some((base, true, false)) = crate::word::array_elements_name(name)
                && !self.session.nounset
                && !crate::stack_budget_exceeded()
                && !self.shadows(base)
                && (!self.has_pending_assignments() || !self.session.is_nameref(base))
                && let Some(joined) = self.session.join_array(base, || " ".into())
            {
                return Ok(joined);
            }
        }
        word.resolve(self)?;
        if spaced {
            word.join_lists_with_space();
        }
        // Explicit parameters have been resolved. The scalar renderer can still
        // ask for the implicit IFS when joining an unquoted star or alternative.
        Ok(word.scalar(
            &|name| {
                if name == "IFS" {
                    Some(self.session.ifs().into_owned())
                } else {
                    self.lookup(name)
                }
            },
            self.session.positional.as_slice(),
        ))
    }

    pub fn pattern(&mut self, word: Word) -> Result<String, Error> {
        self.pattern_with(word, false)
    }

    pub fn extended_pattern(&mut self, word: Word) -> Result<String, Error> {
        self.pattern_with(word, true)
    }

    fn pattern_with(&mut self, mut word: Word, force_extended: bool) -> Result<String, Error> {
        word.resolve(self)?;
        Ok(if force_extended || self.session.shopt.glob.extglob {
            word.extended_pattern(
                &|name| self.lookup(name),
                self.session.positional.as_slice(),
            )
        } else {
            word.pattern(
                &|name| self.lookup(name),
                self.session.positional.as_slice(),
            )
        })
    }

    pub fn regex(&mut self, mut word: Word) -> Result<String, Error> {
        word.resolve(self)?;
        word.join_lists_with_space();
        Ok(word.regex(
            &|name| self.lookup(name),
            self.session.positional.as_slice(),
        ))
    }
}

impl Variables for Expansion<'_> {
    fn parameter_status(&self) -> u8 {
        self.status()
    }
    fn session(&self) -> &Session {
        self.session
    }
    fn visible_nameref(&self, name: &str) -> bool {
        self.session.is_nameref(name) && !self.shadows(name)
    }
    fn scalar_text(&self, name: &str) -> Option<&str> {
        self.borrowed_scalar(name)
    }
    fn get(&self, name: &str) -> Result<Option<String>, &'static str> {
        if self.session.is_nameref(name) && !self.shadows(name) {
            self.session.arithmetic_get(name)
        } else {
            Ok(self.lookup(name))
        }
    }
    fn indexed_decimal(&self, name: &str, index: i64) -> Option<i64> {
        if self.shadows(name) {
            None
        } else {
            self.session.indexed_scalar_decimal(name, index)
        }
    }
    fn set_indexed(&mut self, name: &str, index: i64, value: i64) -> Result<(), &'static str> {
        Variables::set_indexed(self.session, name, index, value)
    }
    fn set(&mut self, name: &str, value: i64) -> Result<(), &'static str> {
        if !self.shadows(name)
            || crate::session::array::subscript(name).is_some()
            || self.session.is_nameref(name)
        {
            return Variables::set(self.session, name, value);
        }
        if self.session.readonly(name) {
            return Err(crate::session::READONLY);
        }
        self.assign(name, &value.to_string());
        Ok(())
    }
    fn set_key(&mut self, name: &str, key: String, value: i64) -> Result<(), &'static str> {
        Variables::set_key(self.session, name, key, value)
    }
    fn is_associative(&self, name: &str) -> bool {
        self.session.is_associative(name)
    }
    fn nounset(&self) -> bool {
        self.session.nounset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(source: &str, env: &mut Expansion<'_>) -> Result<String, Error> {
        env.scalar(crate::parser::expansion_string(source).unwrap())
    }

    #[test]
    fn arithmetic_effects_follow_parameter_expansion_order() {
        let mut session = Session::default();
        session.assign("x", "3");
        let captured = Cell::new(None);
        let mut env = Expansion::new(&mut session, 0, &captured);
        assert_eq!(value("$x$((x=8))$x", &mut env).unwrap(), "388");
        assert_eq!(value("${x:-$((x=1))} $x", &mut env).unwrap(), "8 8");
        assert_eq!(value("${y:=$((x+1))} $y", &mut env).unwrap(), "9 9");
    }

    #[test]
    fn sparse_prefix_array_preserves_an_absent_zero_through_a_reference() {
        let mut session = Session::default();
        session.assign("a", "outer");
        session.declare(
            "declare",
            &["-n".into(), "r=a".into()],
            None,
            0,
            &mut Default::default(),
        );
        let captured = Cell::new(None);
        let mut prefix = [("a".into(), "4".into())];
        let mut arrays = crate::session::array::PrefixArrays::default();
        let mut env = Expansion::with_assignments(&mut session, 0, &captured, &mut prefix, false);
        env.with_staged_bindings(&mut arrays, &mut PrefixSettings::default(), |view| {
            view.session.assign_element("a", 2, "7".into());
            view.session.unset(&["a[0]".into()], &[]);
            Ok(())
        })
        .unwrap();
        assert_eq!(arrays.scalar("a"), Some(None));
        env.session.nounset = true;
        for name in ["a", "r"] {
            let source = format!("p${name}");
            let word = crate::parser::expansion_string(&source).unwrap();
            assert!(
                env.prefix_scalar_word(word, &mut arrays, &mut PrefixSettings::default())
                    .is_err()
            );
        }
        assert_eq!(env.session.get("r").as_deref(), Some("outer"));
    }

    #[test]
    fn writes_to_an_environment_prefix_stay_with_that_command() {
        let mut session = Session::default();
        session.assign("x", "3");
        let captured = Cell::new(None);
        let mut prefix = [("x".into(), "4".into())];
        let mut env = Expansion::with_assignments(&mut session, 0, &captured, &mut prefix, false);
        assert_eq!(value("$((x++))$x", &mut env).unwrap(), "45");
        assert_eq!(session.get("x").as_deref(), Some("3"));
        assert_eq!(prefix[0].1, "5");
    }

    #[test]
    fn missing_parameter_has_mode_specific_exit_status_and_expanded_message() {
        let mut session = Session::default();
        session.command_string = true;
        session.assign("message", "missing input");
        let captured = Cell::new(None);
        let mut env = Expansion::new(&mut session, 0, &captured);
        let missing = value("${missing:?${message}}", &mut env).unwrap_err();
        assert_eq!(missing.to_string(), "missing: missing input");
        assert_eq!(missing.status, 127);
        env.session.command_string = false;
        assert_eq!(value("${missing?}", &mut env).unwrap_err().status, 1);
    }
}
