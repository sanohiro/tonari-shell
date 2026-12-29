use super::{Session, Variable};
use crate::parser::Subscript;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::rc::Rc;

pub(crate) fn subscript(name: &str) -> Option<(&str, &str)> {
    let (base, expr) = name.split_once('[')?;
    Some((base, expr.strip_suffix(']')?))
}

pub(crate) fn absolute_index(offset: i64, last: impl FnOnce() -> Option<i64>) -> Option<i64> {
    if offset < 0 {
        // Adding one to the offset also works when the last index is i64::MAX.
        last()?.checked_add(offset + 1).filter(|&i| i >= 0)
    } else {
        Some(offset)
    }
}

// Command prefixes are normally exported scalars. Keep indexed values made by
// an assignment expression until the command consumes its prepared environment.
#[derive(Default)]
pub(crate) struct PrefixArrays(Vec<(String, Rc<Elements>)>);

impl PrefixArrays {
    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(name, _)| name.as_str())
    }

    // An array without element zero must remain distinct from a pending scalar.
    pub(crate) fn scalar(&self, name: &str) -> Option<Option<&str>> {
        self.0
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, elements)| elements.get(&0))
    }

    pub(crate) fn set_scalar(&mut self, name: &str, value: &str) {
        if let Some((_, elements)) = self.0.iter_mut().find(|(key, _)| key == name) {
            Rc::make_mut(elements).insert(0, value.to_owned());
        }
    }

    pub(crate) fn install(&self, session: &mut Session) {
        for (name, elements) in &self.0 {
            if let Some(var) = session.variables.get_mut(name.as_str()) {
                *var.scalar_mut() = None;
                var.elements = Some(Rc::clone(elements));
                var.array_assigned = true;
                if var.origin != super::BindingOrigin::ExpandingPrefix {
                    session.array_assignment_effects(name);
                }
            }
        }
    }

    pub(crate) fn collect(&mut self, session: &Session, assignments: &mut [(String, String)]) {
        self.0.clear();
        for (name, scalar) in assignments {
            if let Some(var) = session.variables.get(name.as_str()) {
                if let Some(elements) = &var.elements {
                    scalar.clear();
                    scalar.push_str(elements.get(&0).unwrap_or_default());
                    if !self.names().any(|key| key == name) {
                        self.0.push((name.clone(), Rc::clone(elements)));
                    }
                } else if let Some(value) = &var.value {
                    scalar.clone_from(value);
                }
            }
        }
    }
}

pub(crate) enum Element<'a> {
    Indexed(i64),
    Key(&'a str),
}

// An arithmetic failure aborts the current command list even if the
// same diagnostic from assigning the destination would be recoverable.
pub(super) enum TargetError {
    Binding(&'static str),
    Arithmetic(&'static str),
}

impl From<&'static str> for TargetError {
    fn from(error: &'static str) -> Self {
        Self::Binding(error)
    }
}

impl TargetError {
    fn message(self) -> &'static str {
        match self {
            Self::Binding(message) | Self::Arithmetic(message) => message,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetUse {
    Shell,
    Builtin,
    Wait,
}

pub(crate) enum Index {
    Literal(i64),
    Expression(String),
}

impl Index {
    pub(crate) fn new(text: String) -> Self {
        if let Some(number) = Session::plain_decimal(&text) {
            return Self::Literal(number);
        }
        Self::Expression(text)
    }
}

pub(crate) enum ArrayItems {
    Indexed(Vec<(Option<Subscript<Index>>, String)>),
    Associative(Vec<(String, String, bool)>, Option<&'static str>),
}

impl ArrayItems {
    pub(crate) fn initializer_error(&self) -> Option<&'static str> {
        match self {
            Self::Associative(_, error) => *error,
            Self::Indexed(_) => None,
        }
    }
}

// A full mapfile read produces consecutive UTF-8 records. Keep their storage
// together for appends and overwrites that preserve subsequent record offsets.
#[derive(Clone, Default)]
pub(super) struct Records {
    text: String,
    ends: Vec<usize>,
    shifted: bool,
}

impl Records {
    pub(super) fn push(
        &mut self,
        value: &str,
        casing: Option<(super::LetterCase, super::CharacterLocale)>,
    ) {
        use super::{CharacterLocale, LetterCase};
        use crate::pattern::{self, CaseDirection};
        if let Some((mode, locale)) = casing {
            if locale == CharacterLocale::Ascii
                || value.is_ascii()
                    && (locale != CharacterLocale::Turkic
                        || mode.ascii_without_locale(value.as_bytes()))
            {
                let start = self.text.len();
                self.text.push_str(value);
                let added = &mut self.text[start..];
                match mode {
                    LetterCase::Upper => added.make_ascii_uppercase(),
                    LetterCase::Lower => added.make_ascii_lowercase(),
                    LetterCase::Capitalize => pattern::capitalize_ascii(added),
                }
            } else if mode == LetterCase::Capitalize {
                pattern::push_capitalized(&mut self.text, value, locale);
            } else {
                let direction = if mode == LetterCase::Upper {
                    CaseDirection::Upper
                } else {
                    CaseDirection::Lower
                };
                pattern::push_converted(&mut self.text, value, direction, true, None, locale);
            }
        } else {
            self.text.push_str(value);
        }
        self.ends.push(self.text.len());
    }

    fn get(&self, index: usize) -> Option<&str> {
        let end = *self.ends.get(index)?;
        let start = if index == 0 { 0 } else { self.ends[index - 1] };
        Some(&self.text[start..end])
    }

    fn overwrite(&mut self, i: usize, value: &str) -> bool {
        let Some(&end) = self.ends.get(i) else {
            return false;
        };
        let start = if i == 0 { 0 } else { self.ends[i - 1] };
        if end - start == value.len() {
            // SAFETY: Both ends are UTF-8 record boundaries. Replacing this whole
            // record with an equally long str preserves valid UTF-8.
            unsafe { self.text.as_bytes_mut()[start..end].copy_from_slice(value.as_bytes()) };
            return true;
        }
        if i + 1 != self.ends.len() {
            // Moving a compact suffix once costs less than allocating a
            // string per record. Switch to dense storage on a second shift
            // so repeated edits cannot move the same suffix quadratically.
            // Keep large new strings movable, and never reallocate the
            // packed buffer just to accommodate an interior edit.
            let width = end - start;
            let spare = self.text.capacity() - self.text.len();
            if self.shifted || value.len() > 64 * 1024 || value.len() > width + spare {
                return false;
            }
            self.shifted = true;
            self.text.replace_range(start..end, value);
            for offset in &mut self.ends[i..] {
                *offset = *offset - width + value.len();
            }
            if width > value.len() {
                self.trim_large_slack();
            }
            return true;
        }
        self.text.truncate(start);
        self.text.push_str(value);
        self.ends[i] = self.text.len();
        if end - start > value.len() {
            self.trim_large_slack();
        }
        true
    }

    fn trim_large_slack(&mut self) {
        super::trim_vec(&mut self.ends);
        if self.text.capacity() > 256 * 1024 && self.text.len() < self.text.capacity() / 4 {
            self.text.shrink_to_fit();
        }
    }

    fn values(&self) -> impl Iterator<Item = &str> {
        let mut start = 0;
        self.ends.iter().map(move |&end| {
            let value = &self.text[start..end];
            start = end;
            value
        })
    }
}

#[derive(Clone)]
pub(super) enum Elements {
    Records(Records),
    Dense(Vec<String>),
    Associative(super::assoc::Associative),
    Sparse(BTreeMap<i64, String>),
}

impl Elements {
    fn join_into(&self, separator: &str, result: &mut String) {
        result.clear();
        let append = |values: &mut dyn Iterator<Item = &str>, result: &mut String| {
            if let Some(first) = values.next() {
                result.push_str(first);
                for value in values {
                    result.push_str(separator);
                    result.push_str(value);
                }
            }
        };
        match self {
            Self::Dense(values) => append(&mut values.iter().map(String::as_str), result),
            Self::Records(records) if separator.is_empty() => result.push_str(&records.text),
            Self::Records(records) => append(&mut records.values(), result),
            Self::Sparse(values) => append(&mut values.values().map(String::as_str), result),
            Self::Associative(map) => append(&mut map.ordered_values(), result),
        }
    }

    fn join(&self, separator: &str) -> String {
        let join = |values: &mut dyn Iterator<Item = &str>, capacity| {
            let mut result = String::with_capacity(capacity);
            if let Some(first) = values.next() {
                result.push_str(first);
                for value in values {
                    result.push_str(separator);
                    result.push_str(value);
                }
            }
            result
        };
        match self {
            Self::Dense(values) => values.join(separator),
            Self::Records(records) if separator.is_empty() => records.text.clone(),
            Self::Records(records) => join(
                &mut records.values(),
                records.text.len() + records.ends.len().saturating_sub(1) * separator.len(),
            ),
            Self::Sparse(values) => join(
                &mut values.values().map(String::as_str),
                values.len().saturating_sub(1) * separator.len(),
            ),
            Self::Associative(map) => map.join_values(separator),
        }
    }

    pub(super) fn get(&self, index: &i64) -> Option<&str> {
        match self {
            Self::Records(r) => r.get(usize::try_from(*index).ok()?),
            Self::Dense(values) => values
                .get(usize::try_from(*index).ok()?)
                .map(String::as_str),
            Self::Sparse(values) => values.get(index).map(String::as_str),
            Self::Associative(map) => map.get(itoa::Buffer::new().format(*index)),
        }
    }

    fn last_index(&self) -> Option<i64> {
        match self {
            Self::Associative(_) => None,
            Self::Records(r) => r.ends.len().checked_sub(1).map(|i| i as i64),
            Self::Dense(values) => values.len().checked_sub(1).map(|i| i as i64),
            Self::Sparse(values) => values.last_key_value().map(|(&i, _)| i),
        }
    }

    fn indices(&self) -> Vec<i64> {
        match self {
            Self::Associative(_) => Vec::new(),
            Self::Records(r) => (0..r.ends.len() as i64).collect(),
            Self::Dense(values) => (0..values.len() as i64).collect(),
            Self::Sparse(values) => values.keys().copied().collect(),
        }
    }

    pub(super) fn iter(&self) -> Box<dyn Iterator<Item = (i64, &str)> + '_> {
        match self {
            Self::Associative(_) => unreachable!("indexed iterator on associative array"),
            Self::Records(r) => Box::new((0..).zip(r.values())),
            Self::Dense(values) => Box::new((0..).zip(values.iter().map(String::as_str))),
            Self::Sparse(values) => Box::new(values.iter().map(|(&i, v)| (i, v.as_str()))),
        }
    }

    fn make_writable(&mut self) {
        if let Self::Records(records) = self {
            *self = Self::Dense(records.values().map(str::to_owned).collect());
        }
    }

    fn sparse(&mut self) -> &mut BTreeMap<i64, String> {
        if let Self::Dense(values) = self {
            *self = Self::Sparse((0..).zip(std::mem::take(values)).collect());
        }
        let Self::Sparse(values) = self else {
            unreachable!()
        };
        values
    }

    pub(super) fn insert(&mut self, index: i64, value: String) {
        self.insert_text(index, Cow::Owned(value));
    }

    // A bulk overwrite can resize thousands of strings at once. Only
    // reuse exact fits, so growing or shrinking a row retains no slack.
    pub(super) fn insert_record(&mut self, index: i64, line: &str) {
        if let Self::Dense(values) = self
            && let Ok(i) = usize::try_from(index)
            && let Some(slot) = values.get_mut(i)
            && slot.capacity() == line.len()
        {
            line.clone_into(slot);
        } else if !self.write_packed(index, line) {
            self.insert(index, line.to_owned());
        }
    }

    fn write_packed(&mut self, index: i64, value: &str) -> bool {
        let (Self::Records(rows), Ok(i)) = (self, usize::try_from(index)) else {
            return false;
        };
        if i == rows.ends.len() {
            rows.push(value, None);
            return true;
        }
        rows.overwrite(i, value)
    }

    fn insert_text(&mut self, index: i64, value: Cow<'_, str>) {
        if self.write_packed(index, &value) {
            return;
        }
        self.make_writable();
        if let Self::Associative(map) = self {
            map.insert(index.to_string(), value.into_owned());
            return;
        }
        if let Self::Dense(values) = self
            && let Ok(i) = usize::try_from(index)
        {
            if let Some(slot) = values.get_mut(i) {
                match value {
                    Cow::Borrowed(text) => super::copy_text(slot, text),
                    Cow::Owned(text) => *slot = text,
                }
                return;
            }
            if i == values.len() {
                values.push(value.into_owned());
                return;
            }
        }
        self.sparse().insert(index, value.into_owned());
    }

    fn remove(&mut self, index: i64) {
        if let Self::Records(rows) = self {
            let Ok(i) = usize::try_from(index) else {
                return;
            };
            if i >= rows.ends.len() {
                return;
            }
            if i + 1 == rows.ends.len() {
                rows.ends.pop();
                rows.text.truncate(rows.ends.last().copied().unwrap_or(0));
                rows.trim_large_slack();
                return;
            }
        }
        self.make_writable();
        if let Self::Dense(values) = self {
            if index < 0 || index as usize >= values.len() {
                return;
            }
            if index as usize + 1 == values.len() {
                values.pop();
                super::trim_vec(values);
                return;
            }
        }
        self.sparse().remove(&index);
    }
}

impl Variable {
    pub(super) fn make_array(&mut self) -> &mut Elements {
        if self.elements.is_none() {
            self.revive_dynamic = false;
            self.dynamic = false;
        }
        let initial = self.scalar_mut().take();
        self.array_assigned |= initial.is_some();
        Rc::make_mut(
            self.elements
                .get_or_insert_with(|| Rc::new(Elements::Dense(initial.into_iter().collect()))),
        )
    }
}

impl Session {
    pub(super) fn live_dirstack(&self, name: &str) -> bool {
        name == "DIRSTACK" && self.variables.get(name).is_none_or(|var| var.dynamic)
    }

    pub(super) fn active_groups(&self, name: &str) -> bool {
        name == "GROUPS" && !self.groups_unset
    }

    pub(super) fn call_stack_array(name: &str) -> bool {
        matches!(
            name,
            "BASH_SOURCE" | "BASH_LINENO" | "BASH_ARGC" | "BASH_ARGV"
        )
    }

    pub(crate) fn protected_array(&self, name: &str) -> bool {
        self.active_groups(name)
            || name == "FUNCNAME" && !self.funcname_unset
            || Self::call_stack_array(name)
    }

    pub(super) fn builtin_array_parameter(name: &str) -> bool {
        matches!(
            name,
            "BASH_ALIASES"
                | "BASH_CMDS"
                | "BASH_ARGC"
                | "BASH_ARGV"
                | "BASH_LINENO"
                | "BASH_SOURCE"
                | "BASH_VERSINFO"
                | "DIRSTACK"
                | "FUNCNAME"
                | "GROUPS"
                | "PIPESTATUS"
        )
    }

    pub(crate) fn array_parameter(&self, name: &str) -> bool {
        if self.live_dirstack(name) {
            return true;
        }
        self.variables.get(name).map_or_else(
            || Self::builtin_array_parameter(name),
            |var| var.elements.is_some(),
        )
    }

    fn group_ids(&self) -> &'static [String] {
        if self.dynamic.withhold_implicit_read() {
            return &[];
        }
        self.dynamic.groups_read.set(true);
        static GROUPS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
        GROUPS.get_or_init(|| {
            let primary = unsafe { libc::getgid() };
            let n = unsafe { libc::getgroups(0, std::ptr::null_mut()) };
            let mut ids = vec![0; n.max(0) as usize];
            if n > 0 {
                let used = unsafe { libc::getgroups(n, ids.as_mut_ptr()) };
                ids.truncate(used.max(0) as usize);
            }
            if let Some(i) = ids.iter().position(|&id| id == primary) {
                ids.swap(0, i);
            } else {
                ids.insert(0, primary);
            }
            ids.into_iter().map(|id| id.to_string()).collect()
        })
    }

    pub fn valid_target(&self, target: &str) -> bool {
        self.check_target(target, false)
    }

    pub fn valid_builtin_target(&self, target: &str) -> bool {
        self.check_target(target, !self.shopt.array_expand_once)
    }

    // Validate the name now. read and printf evaluate its numeric subscript
    // exactly once, when writing, and report a range error as a failed write.
    pub(super) fn valid_output_target(&self, target: &str) -> bool {
        if let Some((base, _)) = subscript(target)
            && !self.is_associative(base)
        {
            return Self::valid_reference_target(target);
        }
        self.valid_builtin_target(target)
    }

    fn check_target(&self, target: &str, check_syntax: bool) -> bool {
        let Some((base, expr)) = subscript(target) else {
            return super::is_identifier(target);
        };
        if !super::is_identifier(base) {
            return false;
        }
        if !self.is_associative(base) {
            return self.resolve_index(base, expr).is_ok();
        }
        !expr.is_empty()
            && (!check_syntax
                || crate::parser::index_end(&target[base.len()..]).ok()
                    == Some(target.len() - base.len()))
    }

    pub fn assign_target(&mut self, target: &str, value: &str) -> Result<(), &'static str> {
        self.assign_shell_target(target, value)
            .map_err(TargetError::message)
    }

    pub(super) fn assign_shell_target(
        &mut self,
        target: &str,
        value: &str,
    ) -> Result<(), TargetError> {
        self.assign_target_value(target, value, TargetUse::Shell)
    }

    pub fn assign_builtin_target(&mut self, target: &str, value: &str) -> Result<(), &'static str> {
        if !target.ends_with('+') && self.assign_existing_literal(target, value) {
            return Ok(());
        }
        self.assign_target_value(target, value, TargetUse::Builtin)
            .map_err(TargetError::message)
    }

    pub(crate) fn assign_wait_pid(
        &mut self,
        target: &str,
        pid: libc::pid_t,
    ) -> Result<(), &'static str> {
        self.assign_target_value(target, &pid.to_string(), TargetUse::Wait)
            .map_err(TargetError::message)
    }

    pub(super) fn stored_target_key(&mut self, expr: &str) -> Result<String, TargetError> {
        let key =
            crate::arithmetic::expanded_data_key(expr, self).map_err(TargetError::Arithmetic)?;
        if key.is_empty() {
            return Err(TargetError::Binding("bad array subscript"));
        }
        Ok(key)
    }

    fn assign_target_value(
        &mut self,
        target: &str,
        value: &str,
        kind: TargetUse,
    ) -> Result<(), TargetError> {
        let literal_key =
            kind != TargetUse::Shell && self.shopt.array_expand_once && target.ends_with(']');
        let resolved = self.reference_name(target)?;
        let stored = resolved != target && !target.contains('[');
        let target = resolved.as_ref();
        let element = subscript(target);
        let base = element.map_or(target, |(base, _)| base);
        if self.readonly(base) {
            return Err(TargetError::Binding(crate::session::READONLY));
        }
        if kind == TargetUse::Wait && element.is_some() && self.protected_array(base) {
            return Err(TargetError::Binding("variable may not be assigned a value"));
        }
        if self.is_nameref(base) && (element.is_some() || !Self::valid_reference_target(value)) {
            return Err(TargetError::Binding("invalid name reference"));
        }
        let number;
        let value = if self.integer(base) && (element.is_some() || !self.live_text_setter(base)) {
            number = crate::arithmetic::run(value, self)
                .map_err(TargetError::Arithmetic)?
                .to_string();
            number.as_str()
        } else {
            value
        };
        if let Some((base, expr)) = element {
            if !super::is_identifier(base) {
                return Err(TargetError::Binding("invalid variable name"));
            }
            if self.is_associative(base) {
                let key = if literal_key {
                    if expr.is_empty() {
                        return Err(TargetError::Binding("bad array subscript"));
                    }
                    expr.to_owned()
                } else if stored {
                    self.stored_target_key(expr)?
                } else if kind == TargetUse::Wait {
                    self.wait_key(expr)?
                } else {
                    self.subscript_key(expr)?
                };
                return self
                    .assign_key(base, key, value.into())
                    .map_err(TargetError::Binding);
            }
            let index = if stored || kind != TargetUse::Shell {
                let index =
                    crate::arithmetic::data_index(expr, self).map_err(TargetError::Arithmetic)?;
                self.relative_index(base, index)?
            } else {
                self.resolve_index(base, expr)?
            };
            self.assign_element(base, index, value.into());
        } else {
            if !super::is_identifier(target) {
                return Err(TargetError::Binding("invalid variable name"));
            }
            self.assign(target, value);
        }
        Ok(())
    }

    fn debug_frames(&self) -> impl DoubleEndedIterator<Item = &[String]> {
        if !self.dynamic.withhold_implicit_read() && self.function_depth == 0 {
            self.debug_base
                .get_or_init(|| self.positional.as_slice().to_vec());
        }
        self.debug_base
            .get()
            .into_iter()
            .map(Vec::as_slice)
            .chain(self.debug_args.iter().map(super::DebugArguments::as_slice))
    }

    pub(crate) fn indices(&self, name: &str) -> Vec<i64> {
        if self.live_pipeline_status(name) {
            let len = usize::from(self.pipe_status.first.is_some()) + self.pipe_status.rest.len();
            return (0..len as i64).collect();
        }
        if self.live_dirstack(name) {
            self.dynamic.observe_dirstack();
            return (0..=self.dir_stack.len() as i64).collect();
        }
        if let Some(v) = self.variables.get(name).filter(|v| !v.dynamic) {
            return v.elements.as_ref().map_or_else(
                || (v.value.is_some()).then_some(0).into_iter().collect(),
                |elements| elements.indices(),
            );
        }
        let len = self.implicit_indices_len(name);
        (0..len as i64).collect()
    }

    fn implicit_array_len(&self, name: &str) -> usize {
        match name {
            "BASH_ARGV" => self.debug_frames().map(<[String]>::len).sum(),
            "BASH_ARGC" => self.debug_frames().count(),
            "GROUPS" => self.group_ids().len(),
            // The last member is the native machine type.
            "BASH_VERSINFO" => super::BASH_VERSINFO.len() + 1,
            "FUNCNAME" if !self.in_function() => 0,
            "FUNCNAME" => self.function_names.len(),
            "BASH_LINENO" => self.call_lines.len(),
            "BASH_SOURCE" => self.source_names.len(),
            _ => 0,
        }
    }

    fn implicit_indices_len(&self, name: &str) -> usize {
        let len = self.implicit_array_len(name);
        if len > 0 {
            len
        } else {
            usize::from(self.inherited_value(name).is_some())
        }
    }

    pub(crate) fn element(&self, name: &str, index: i64) -> Option<String> {
        if self.live_pipeline_status(name) {
            return self
                .pipe_status
                .first
                .iter()
                .chain(&self.pipe_status.rest)
                .nth(index as usize)
                .map(u8::to_string);
        }
        if self.live_dirstack(name) {
            self.dynamic.observe_dirstack();
            return self.stack_entry(index.try_into().ok()?);
        }
        if let Some(v) = self.variables.get(name).filter(|v| !v.dynamic) {
            return match v.elements.as_ref() {
                Some(a) => a.get(&index).map(str::to_owned),
                None if index == 0 => v.value.clone(),
                _ => None,
            };
        }
        match name {
            "BASH_ARGV" => {
                let mut offset = usize::try_from(index).ok()?;
                self.debug_frames().rev().find_map(|args| {
                    if offset < args.len() {
                        Some(args[args.len() - 1 - offset].clone())
                    } else {
                        offset -= args.len();
                        None
                    }
                })
            }
            "BASH_ARGC" => self
                .debug_frames()
                .rev()
                .nth(index as usize)
                .map(|v| v.len().to_string()),
            "GROUPS" => self.group_ids().get(usize::try_from(index).ok()?).cloned(),
            "BASH_VERSINFO" => match index {
                5 => Some(Self::machine_type()),
                i => super::BASH_VERSINFO
                    .get(usize::try_from(i).ok()?)
                    .map(|s| (*s).into()),
            },
            "FUNCNAME" if !self.in_function() => None,
            "FUNCNAME" => self
                .function_names
                .iter()
                .rev()
                .nth(index as usize)
                .cloned(),
            "BASH_LINENO" => self
                .call_lines
                .iter()
                .rev()
                .nth(index as usize)
                .map(usize::to_string),
            "BASH_SOURCE" => self
                .source_names
                .iter()
                .rev()
                .nth(index as usize)
                .map(ToString::to_string),
            _ if index == 0 => self.inherited_value(name),
            _ => None,
        }
    }

    pub(crate) fn stored_array(&self, name: &str) -> bool {
        !self.live_pipeline_status(name)
            && self
                .variables
                .get(name)
                .is_some_and(|v| !v.nameref && !v.dynamic && v.elements.is_some())
    }

    pub fn array_names(&self) -> Vec<String> {
        let mut names: Vec<_> = self
            .variables
            .iter()
            .filter(|(_, v)| v.elements.is_some() && v.array_assigned)
            .map(|(key, _)| key.to_string())
            .collect();
        if self.live_dirstack("DIRSTACK") {
            names.push("DIRSTACK".into());
        }
        for name in ["BASH_ALIASES", "BASH_CMDS"] {
            if self.live_table(name) {
                names.push(name.into());
            }
        }
        names.push("BASH_ARGC".into());
        names.push("BASH_ARGV".into());
        names.push("BASH_SOURCE".into());
        names.push("BASH_LINENO".into());
        names.push("BASH_VERSINFO".into());
        if self.active_groups("GROUPS") {
            names.push("GROUPS".into());
        }
        if self.pipe_status.first.is_some() {
            names.push("PIPESTATUS".into());
        }
        if self.in_function() {
            names.push("FUNCNAME".into());
        }
        names.sort_unstable();
        names.dedup();
        names
    }

    pub(crate) fn referenced_array_len(&self, name: &str) -> Option<usize> {
        let target = if self.is_nameref(name) {
            self.scalar_reference_target(name)?
        } else {
            name
        };
        self.stored_array_len(target)
    }

    pub(crate) fn initialized_array(&self, name: &str) -> bool {
        let Ok(base) = self.reference_name(name) else {
            return false;
        };
        if self.live_dirstack(&base) {
            return true;
        }
        self.variables.get(base.as_ref()).map_or_else(
            || Self::builtin_array_parameter(&base),
            |var| var.array_assigned || var.dynamic && var.elements.is_some(),
        )
    }

    pub(crate) fn stored_array_len(&self, name: &str) -> Option<usize> {
        if self.live_dirstack(name) {
            self.dynamic.observe_dirstack();
            return Some(self.dir_stack.len() + 1);
        }
        if self.active_groups(name) && !self.variables.contains_key(name) {
            return Some(self.group_ids().len());
        }
        if self.live_table(name) {
            return Some(if name == "BASH_ALIASES" {
                self.aliases.0.as_ref().map_or(0, |m| m.len())
            } else {
                self.hashes.items().count()
            });
        }
        if self.live_pipeline_status(name) {
            return None;
        }
        let var = self.variables.get(name)?;
        if var.dynamic && self.protected_array(name) {
            return Some(self.implicit_indices_len(name));
        }
        match var.elements.as_deref()? {
            Elements::Dense(values) => Some(values.len()),
            Elements::Sparse(values) => Some(values.len()),
            Elements::Records(records) => Some(records.ends.len()),
            Elements::Associative(map) => Some(map.len()),
        }
    }

    pub(crate) fn stored_associative_slice(
        &self,
        name: &str,
        offset: i64,
        count: usize,
        keys: bool,
    ) -> Option<Vec<String>> {
        let name = self.reference_name(name).ok()?;
        if self.live_table(&name) {
            return None;
        }
        let map = self.variables.get(name.as_ref())?.associative()?;
        let len = map.len();
        let start = if offset < 0 {
            match (len as i64).saturating_add(offset) {
                -1 => 0,
                n => usize::try_from(n).unwrap_or(len),
            }
        } else {
            offset.saturating_sub(1).max(0) as usize
        }
        .min(len);
        Some(if keys {
            map.ordered_keys()[start..start.saturating_add(count).min(len)].to_vec()
        } else {
            map.ordered_values()
                .skip(start)
                .take(count)
                .map(str::to_owned)
                .collect()
        })
    }

    pub(crate) fn stored_indexed_slice(
        &self,
        name: &str,
        offset: i64,
        count: usize,
    ) -> Option<Vec<String>> {
        let resolved = self.reference_name(name).ok()?;
        let name = resolved.as_ref();
        let variable = self.variables.get(name)?;
        if variable.dynamic || self.live_pipeline_status(name) {
            return None;
        }
        let elements = variable.elements.as_deref()?;
        let start = self.relative_index(name, offset).ok();
        let range = |len: usize| {
            let from = start.map_or(len, |i| (i as usize).min(len));
            from..from.saturating_add(count).min(len)
        };
        match elements {
            Elements::Associative(_) => None,
            Elements::Sparse(values) => Some(start.map_or_else(Vec::new, |i| {
                values
                    .range(i..)
                    .take(count)
                    .map(|(_, value)| value.clone())
                    .collect()
            })),
            Elements::Dense(values) => Some(values[range(values.len())].to_vec()),
            Elements::Records(records) => Some(
                range(records.ends.len())
                    .filter_map(|i| records.get(i).map(str::to_owned))
                    .collect(),
            ),
        }
    }

    pub(crate) fn stored_indexed_element(&self, name: &str, index: i64) -> Option<Option<&str>> {
        if index < 0 || Self::builtin_array_parameter(name) {
            return None;
        }
        let var = self.variables.get(name)?;
        if var.dynamic || var.nameref {
            return None;
        }
        let elements = var.elements.as_deref()?;
        match elements {
            Elements::Dense(values) => Some(values.get(index as usize).map(String::as_str)),
            Elements::Sparse(values) => Some(values.get(&index).map(String::as_str)),
            Elements::Records(records) => Some(records.get(index as usize)),
            Elements::Associative(_) => None,
        }
    }

    pub(crate) fn assign_existing_joined_array(
        &mut self,
        dest: &str,
        source: &str,
        is_at: bool,
    ) -> bool {
        if dest == source
            || self.allexport
            || self.nounset
            || !Self::ordinary_assignment(dest)
            || Self::builtin_readonly(dest)
            || Self::builtin_array_parameter(source)
        {
            return false;
        }
        let dest_ok = self.variables.get(dest).is_some_and(|v| {
            !v.readonly
                && !v.nameref
                && !v.integer
                && !v.dynamic
                && !v.revive_dynamic
                && !v.exported
                && v.elements.is_none()
                && v.letter_case.is_none()
        });
        if !dest_ok {
            return false;
        }
        let source_ok = self
            .variables
            .get(source)
            .is_some_and(|v| !v.dynamic && !v.nameref && v.elements.is_some());
        if !source_ok {
            return false;
        }
        let mut sep_buf = [0u8; 4];
        let sep_len = if is_at {
            sep_buf[0] = b' ';
            1
        } else {
            match self.ifs().chars().next() {
                Some(ch) => ch.encode_utf8(&mut sep_buf).len(),
                None => 0,
            }
        };
        let sep = std::str::from_utf8(&sep_buf[..sep_len]).unwrap();
        // Take the destination String out temporarily to join without allocating a fresh buffer.
        let mut buf = self
            .variables
            .value_mut(dest, false)
            .and_then(|v| v.value.take())
            .unwrap_or_default();
        if let Some(elements) = self
            .variables
            .get(source)
            .and_then(|v| v.elements.as_deref())
        {
            elements.join_into(sep, &mut buf);
        }
        if let Some(var) = self.variables.value_mut(dest, false) {
            var.value = Some(buf);
            var.char_count.set(0);
            var.declared = true;
            return true;
        }
        false
    }

    pub(crate) fn push_existing_indexed(&mut self, name: &str, value: &str) -> bool {
        if self.allexport
            || Self::builtin_readonly(name)
            || Self::builtin_array_parameter(name)
            || !Self::ordinary_assignment(name)
        {
            return false;
        }
        let Some(var) = self.variables.value_mut(name, false) else {
            return false;
        };
        if var.readonly
            || var.nameref
            || var.integer
            || var.dynamic
            || var.revive_dynamic
            || var.exported
            || var.letter_case.is_some()
        {
            return false;
        }
        let Some(elements) = var.elements.as_mut() else {
            return false;
        };
        match Rc::make_mut(elements) {
            Elements::Dense(values) => {
                values.push(value.to_owned());
                var.array_assigned = true;
                true
            }
            Elements::Records(rows) => {
                rows.push(value, None);
                var.array_assigned = true;
                true
            }
            Elements::Sparse(_) | Elements::Associative(_) => false,
        }
    }

    pub(crate) fn join_array<'a>(
        &self,
        name: &str,
        separator: impl FnOnce() -> std::borrow::Cow<'a, str>,
    ) -> Option<String> {
        let name = self.reference_name(name).ok()?;
        if self.live_pipeline_status(&name) || self.live_table(&name) {
            return None;
        }
        let var = self
            .variables
            .get(name.as_ref())
            .filter(|var| !var.dynamic)?;
        let elements = var.elements.as_deref()?;
        Some(elements.join(&separator()))
    }

    pub fn append_array_fields(&self, name: &str, keys: bool, fields: &mut Vec<String>) -> bool {
        let Ok(resolved) = self.reference_name(name) else {
            return false;
        };
        !self.live_pipeline_status(&resolved)
            && self.append_resolved_fields(&resolved, keys, fields)
    }

    fn append_resolved_fields(&self, name: &str, keys: bool, fields: &mut Vec<String>) -> bool {
        if !keys && self.active_groups(name) && !self.variables.contains_key(name) {
            fields.extend_from_slice(self.group_ids());
            return true;
        }
        let snapshot;
        let elements = if self.live_table(name) {
            snapshot = Elements::Associative(self.table_snapshot(name));
            &snapshot
        } else if let Some(elements) = self
            .variables
            .get(name)
            .filter(|v| !v.dynamic)
            .and_then(|v| v.elements.as_deref())
        {
            elements
        } else {
            return false;
        };
        let mut decimal = itoa::Buffer::new();
        match (elements, keys) {
            (Elements::Associative(map), true) => fields.extend_from_slice(map.ordered_keys()),
            (Elements::Associative(map), false) => {
                fields.extend(map.ordered_values().map(str::to_owned))
            }
            (Elements::Sparse(values), true) => {
                fields.extend(values.keys().map(|&i| decimal.format(i).to_owned()))
            }
            (Elements::Sparse(values), false) => fields.extend(values.values().cloned()),
            (Elements::Dense(values), false) => fields.extend_from_slice(values),
            (Elements::Records(records), false) => {
                fields.extend(records.values().map(str::to_owned))
            }
            (Elements::Dense(_) | Elements::Records(_), true) => {
                let count = elements.last_index().map_or(0, |last| last as usize + 1);
                fields.extend((0..count).map(|i| decimal.format(i).to_owned()));
            }
        }
        true
    }

    pub fn array_values(&self, name: &str) -> Vec<String> {
        let Ok(resolved) = self.reference_name(name) else {
            return Vec::new();
        };
        let name = resolved.as_ref();
        let mut values = Vec::new();
        if self.append_resolved_fields(name, false, &mut values) {
            return values;
        }
        if !self.variables.contains_key(name) {
            match name {
                "BASH_ARGV" => {
                    return self
                        .debug_frames()
                        .rev()
                        .flat_map(|args| args.iter().rev().cloned())
                        .collect();
                }
                "BASH_ARGC" => {
                    return self
                        .debug_frames()
                        .rev()
                        .map(|args| args.len().to_string())
                        .collect();
                }
                _ => {}
            }
        }
        self.indices(name)
            .into_iter()
            .filter_map(|index| self.element(name, index))
            .collect()
    }

    // The caller restores the original COMPREPLY binding immediately afterwards.
    // A callback may redirect the name through a nameref or share its storage.
    pub(crate) fn take_completion_reply(&mut self) -> Vec<String> {
        if let Some(variable) = self.variables.get_mut("COMPREPLY")
            && !variable.nameref
            && let Some(Elements::Dense(values)) = variable.elements.as_mut().and_then(Rc::get_mut)
        {
            return std::mem::take(values);
        }
        self.array_values("COMPREPLY")
    }

    pub(crate) fn store_completions(
        &mut self,
        name: &str,
        words: Vec<String>,
    ) -> Result<bool, &'static str> {
        let target = self.reference_name(name)?;
        if self.readonly(&target) {
            return Err(crate::session::READONLY);
        }
        if self.protected_array(&target) {
            return Ok(false);
        }
        if self.is_associative(&target) || !super::is_identifier(&target) {
            return Err("not an indexed array");
        }
        let matched = !words.is_empty();
        if let Some(variable) = self.variables.get_mut(target.as_ref()) {
            variable.mark_declared();
            variable.array_assigned = true;
            *variable.scalar_mut() = None;
            variable.elements = Some(Rc::new(Elements::Dense(words)));
        } else {
            self.store_elements(&target, Elements::Dense(words), false);
        }
        Ok(matched)
    }

    pub(crate) fn append_literal_element(&mut self, target: &str, suffix: &str) -> bool {
        let Some((name, key)) = subscript(target) else {
            return false;
        };
        let element = if self.is_associative(name) {
            if key.is_empty() || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                return false;
            }
            Element::Key(key)
        } else if let Some(index) = Self::plain_decimal(key) {
            Element::Indexed(index)
        } else {
            return false;
        };
        self.append_element_text(name, element, suffix)
    }

    pub(crate) fn append_element_text(
        &mut self,
        name: &str,
        element: Element<'_>,
        suffix: &str,
    ) -> bool {
        if !Self::ordinary_assignment(name)
            || self.live_table(name)
            || self.protected_array(name)
            || self.allexport
        {
            return false;
        }
        let Some(v) = self.variables.value_mut(name, false) else {
            return false;
        };
        if v.dynamic || v.nameref || v.readonly || v.integer || v.letter_case.is_some() {
            return false;
        }
        let Some(elements) = &mut v.elements else {
            return false;
        };
        let element = match (Rc::make_mut(elements), element) {
            (Elements::Records(rows), Element::Indexed(i))
                if i >= 0 && (i as usize) < rows.ends.len() =>
            {
                if suffix.is_empty() {
                    return true;
                }
                if i as usize + 1 != rows.ends.len() {
                    return false;
                }
                rows.text.push_str(suffix);
                rows.ends[i as usize] = rows.text.len();
                return true;
            }
            (Elements::Associative(map), Element::Key(key)) => {
                return map.append_value(key, suffix);
            }
            (Elements::Dense(values), Element::Indexed(i)) => {
                usize::try_from(i).ok().and_then(|i| values.get_mut(i))
            }
            (Elements::Sparse(values), Element::Indexed(i)) => values.get_mut(&i),
            _ => None,
        };
        if let Some(value) = element {
            value.push_str(suffix);
            true
        } else {
            false
        }
    }

    pub(crate) fn indexed_receiver<'a>(
        &mut self,
        name: &'a str,
        replace_associative: bool,
    ) -> Result<std::borrow::Cow<'a, str>, &'static str> {
        let target = self.reference_name(name)?;
        if !super::is_identifier(&target) {
            return Err("array destination must be a variable name");
        }
        if self.protected_array(&target) {
            return Err("variable may not be assigned a value");
        }
        if Self::builtin_readonly(&target) {
            return Err(crate::session::READONLY);
        }
        if !replace_associative && self.live_table(&target) {
            return Err("not an indexed array");
        }
        if let Some(var) = self.variables.get_mut(target.as_ref()) {
            if var.readonly {
                return Err(crate::session::READONLY);
            }
            if !replace_associative && var.associative().is_some() {
                return Err("not an indexed array");
            }
            if var.nameref {
                diagnostic!("warning: {target}: removing nameref attribute");
                var.nameref = false;
            }
        }
        Ok(target)
    }

    // Store each converted integer immediately: the next read field can refer to it.
    pub(super) fn assign_input_element(
        &mut self,
        name: &str,
        index: i64,
        text: &str,
    ) -> Result<(), &'static str> {
        let value = if self.integer(name) && Self::plain_decimal(text).is_none() {
            crate::arithmetic::run(text, self)?.to_string()
        } else {
            text.to_owned()
        };
        self.assign_element(name, index, value);
        Ok(())
    }

    pub fn replace_array(&mut self, name: &str, mut values: Vec<String>) {
        if let Some(upper) = self.variables.get(name).and_then(|v| v.letter_case) {
            for v in &mut values {
                *v = self.convert_case(std::mem::take(v), Some(upper));
            }
        }
        self.replace_input_elements(name, Elements::Dense(values));
    }

    pub(super) fn replace_input_elements(&mut self, name: &str, values: Elements) {
        // An empty receiver is also used while mapfile waits for its
        // first record. Only an actual empty string means unlimited.
        let pending_limit = matches!(name, "HISTSIZE" | "HISTFILESIZE") && values.get(&0).is_none();
        self.store_elements(name, values, false);
        if !pending_limit {
            self.input_array_effects(name);
        }
    }

    // Bulk readers bypass store_element. Replacing element zero still
    // changes the shell setting, including command lookup and history.
    pub(super) fn input_array_effects(&mut self, name: &str) {
        if Self::time_locale_variable(name) {
            self.refresh_binding_setting(name);
        } else {
            self.array_assignment_effects(name);
        }
    }

    pub(crate) fn assign_expanded_array(
        &mut self,
        name: &str,
        append: bool,
        items: ArrayItems,
    ) -> Result<(), &'static str> {
        if let ArrayItems::Indexed(words) = &items
            && !append
            && super::is_identifier(name)
            && !self.protected_array(name)
            && self.variables.get(name).is_none_or(|v| {
                !v.readonly
                    && !v.dynamic
                    && !v.integer
                    && !v.nameref
                    && v.letter_case.is_none()
                    && v.associative().is_none()
            })
            && words.iter().all(|(index, _)| index.is_none())
        {
            let ArrayItems::Indexed(words) = items else {
                unreachable!()
            };
            let values = words.into_iter().map(|(_, value)| value).collect();
            self.store_elements(name, Elements::Dense(values), false);
            self.array_assignment_effects(name);
            return Ok(());
        }
        self.assign_array(name, append, items, false)
    }

    pub(super) fn array_assignment_effects(&mut self, name: &str) {
        if let Some(setting) = super::BindingSetting::named(name) {
            setting.refresh(self, name);
        } else if !Self::ordinary_assignment(name) {
            self.apply_variable_effects(name, self.get(name).as_deref().unwrap_or(""));
        }
    }

    pub fn assign_array(
        &mut self,
        name: &str,
        append: bool,
        items: ArrayItems,
        global: bool,
    ) -> Result<(), &'static str> {
        let resolved = self.reference_name(name)?;
        let name = resolved.as_ref();
        if self.protected_array(name) {
            return Ok(());
        }
        if subscript(name).is_some() {
            return Err("cannot assign an array to an array element");
        }
        // Expanded, unnumbered words can extend an ordinary array in place.
        // Check the last index before writing so an overflowing append is atomic.
        if append
            && !global
            && let ArrayItems::Indexed(words) = &items
            && let Some(var) = self.variables.value_mut(name, false)
            && !var.dynamic
            && !var.readonly
            && !var.integer
            && !var.nameref
            && var.letter_case.is_none()
            && var.associative().is_none()
            && words.iter().all(|(index, _)| index.is_none())
        {
            let last = var
                .elements
                .as_deref()
                .and_then(Elements::last_index)
                .unwrap_or(if var.value.is_some() { 0 } else { -1 });
            last.checked_add(words.len() as i64)
                .ok_or(crate::session::SUBSCRIPT_RANGE)?;
            let array = var.make_array();
            let ArrayItems::Indexed(words) = items else {
                unreachable!()
            };
            let words = words.into_iter().map(|(_, word)| word);
            if let Elements::Dense(values) = array {
                values.extend(words);
            } else {
                for (offset, word) in words.enumerate() {
                    array.insert(last + (offset as i64 + 1), word);
                }
            }
            var.mark_declared();
            var.array_assigned = true;
            self.array_assignment_effects(name);
            return Ok(());
        }
        let mut var = self.declared_variable(name, global).unwrap_or_default();
        if var.readonly {
            return Err(crate::session::READONLY);
        }
        var.nameref = false;
        let result = self.array_items(name, global, &mut var, append, &items);
        if self.store_variable(name, var, global) {
            self.array_assignment_effects(name);
        }
        result
    }

    // Arithmetic can read or modify earlier entries, including through a nameref.
    // Temporarily expose the in-progress value to the ordinary arithmetic evaluator.
    pub(super) fn initializer_number(
        &mut self,
        name: &str,
        var: &Variable,
        map: &mut Elements,
        visible: bool,
        expression: &str,
        evaluate: fn(&str, &mut Session) -> Result<i64, &'static str>,
    ) -> Result<i64, &'static str> {
        if let Some(number) = Self::plain_decimal(expression) {
            return Ok(number);
        }
        if !visible {
            return evaluate(expression, self);
        }
        if let Some((base, index)) = subscript(expression)
            && base == name
            && !matches!(map, Elements::Associative(_))
            && let Some(index) = Self::plain_decimal(index)
            && let Some(value) = map.get(&index).and_then(Self::plain_decimal)
        {
            return Ok(value);
        }
        let mut current = var.clone();
        *current.scalar_mut() = None;
        current.elements = Some(Rc::new(std::mem::replace(map, Elements::Dense(Vec::new()))));
        let previous = self.variables.insert(name.into(), current);
        let result = evaluate(expression, self);
        let mut current = self.variables.remove(name).expect("active initializer");
        if let Some(previous) = previous {
            self.variables.insert(name.into(), previous);
        }
        *map = Rc::unwrap_or_clone(current.elements.take().expect("indexed initializer"));
        result
    }

    pub(super) fn array_integer(
        &mut self,
        name: &str,
        var: &mut Variable,
        global: bool,
        lhs: Option<&str>,
        expression: &str,
    ) -> Result<String, &'static str> {
        if global
            && self
                .locals
                .iter()
                .any(|scope| scope.variables.contains_key(name))
        {
            return self.integer_value(lhs, expression, lhs.is_some());
        }
        // The evaluator reads the declaration's attributes and can write other
        // elements. Release a duplicate reference from the previous live binding
        // so a scalar RHS or a sibling write need not clone the whole array.
        let mut active = var.clone();
        active.elements = var.elements.take();
        let mut previous = self.variables.insert(name.into(), active);
        let shared = previous
            .as_ref()
            .and_then(|v| v.elements.as_ref())
            .zip(self.variables.get(name).and_then(|v| v.elements.as_ref()))
            .is_some_and(|(a, b)| Rc::ptr_eq(a, b));
        if shared && let Some(previous) = &mut previous {
            previous.elements.take();
        }
        let result = self.integer_value(lhs, expression, lhs.is_some());
        var.elements = self.variables.remove(name).and_then(|v| v.elements);
        if let Some(mut previous) = previous {
            if shared {
                previous.elements = var.elements.clone();
            }
            self.variables.insert(name.into(), previous);
        }
        result
    }

    // A completed write can take the table's reference when its working copy
    // is the sole other owner. A saved local or another snapshot keeps it shared.
    pub(super) fn detach_array(&mut self, name: &str, global: bool, var: &Variable) {
        if let Some(elements) = &var.elements
            && Rc::strong_count(elements) == 2
        {
            let saved = global
                .then(|| {
                    self.locals
                        .iter_mut()
                        .find_map(|scope| scope.variables.get_mut(name))
                })
                .flatten();
            let active = match saved {
                Some(v) => v.as_mut(),
                None => self.variables.get_mut(name),
            };
            if let Some(active) = active
                && active
                    .elements
                    .as_ref()
                    .is_some_and(|old| Rc::ptr_eq(old, elements))
            {
                active.elements.take();
            }
        }
    }

    pub(super) fn array_items(
        &mut self,
        name: &str,
        global: bool,
        var: &mut Variable,
        append: bool,
        items: &ArrayItems,
    ) -> Result<(), &'static str> {
        if var.dynamic
            && matches!(name, "BASH_ALIASES" | "BASH_CMDS")
            && let ArrayItems::Associative(items, _) = items
        {
            for (key, value, concat) in items {
                let value = if *concat {
                    self.assoc_value(name, key).unwrap_or_default().to_owned() + value
                } else {
                    value.clone()
                };
                self.assign_key(name, key.clone(), value)?;
            }
            return Ok(());
        }
        // Indexed arithmetic exposes the in-progress map through initializer_number.
        // Associative arithmetic can consult the previous table for nonliteral expressions.
        if !var.dynamic
            && (!var.integer
                || match items {
                    ArrayItems::Indexed(_) => true,
                    ArrayItems::Associative(items, _) => {
                        append
                            && (!global
                                || !self
                                    .locals
                                    .iter()
                                    .any(|scope| scope.variables.contains_key(name)))
                            || items.iter().all(|(key, value, concat)| {
                                Self::plain_decimal(value).is_some()
                                    && (!concat
                                        || var
                                            .associative()
                                            .and_then(|map| map.get(key))
                                            .is_none_or(|s| Self::plain_decimal(s).is_some()))
                            })
                    }
                })
        {
            self.detach_array(name, global, var);
        }
        let items = match items {
            ArrayItems::Associative(items, _) => {
                var.array_assigned = true;
                var.mark_declared();
                let integer = var.integer;
                let letter_case = var.letter_case;
                let map = var.make_associative()?;
                let prior = (!append).then(|| std::mem::take(map));
                for (key, value, concat) in items {
                    if !integer
                        && *concat
                        && letter_case.is_none()
                        && var.make_associative()?.append_value(key, value)
                    {
                        continue;
                    }
                    let old = if *concat {
                        var.associative()
                            .and_then(|map| map.get(key))
                            .or_else(|| prior.as_ref().and_then(|map| map.get(key)))
                    } else {
                        None
                    };
                    let value = if integer
                        && append
                        && (Self::plain_decimal(value).is_none()
                            || old.is_some_and(|s| Self::plain_decimal(s).is_none()))
                    {
                        let lhs = old.map(str::to_owned);
                        self.array_integer(name, var, global, lhs.as_deref(), value)?
                    } else if integer {
                        self.integer_value(old, value, *concat)?
                    } else if *concat {
                        old.unwrap_or_default().to_owned() + value
                    } else {
                        value.clone()
                    };
                    var.make_associative()?
                        .insert(key.clone(), self.convert_case(value, letter_case));
                }
                return Ok(());
            }
            ArrayItems::Indexed(items) if var.associative().is_none() => items,
            _ => return Err("cannot convert associative to indexed array"),
        };
        let mut map = if append {
            var.elements.take().map_or_else(
                || Elements::Dense(var.scalar_mut().take().into_iter().collect()),
                Rc::unwrap_or_clone,
            )
        } else {
            Elements::Dense(Vec::with_capacity(items.len()))
        };
        // With declare -g, an existing local still controls name resolution.
        let visible = !global
            || !self
                .locals
                .iter()
                .any(|scope| scope.variables.contains_key(name));
        let result = (|| {
            let mut next = map.last_index().map_or(Some(0), |i| i.checked_add(1));
            for (index, value) in items {
                let concat = index.as_ref().is_some_and(|s| s.append);
                let index = match index.as_ref().map(|s| &s.index) {
                    Some(Index::Literal(i)) => Some(*i),
                    Some(Index::Expression(expr)) if expr.is_empty() => {
                        return Err("bad array subscript");
                    }
                    Some(Index::Expression(expr)) if matches!(expr.as_str(), "*" | "@") => {
                        return Err("cannot assign to non-numeric index");
                    }
                    Some(Index::Expression(expr)) => Some(self.initializer_number(
                        name,
                        var,
                        &mut map,
                        visible,
                        expr,
                        |s, vars| crate::arithmetic::data_index(s, vars),
                    )?),
                    None => None,
                };
                let i = match index {
                    Some(n) if n < 0 => map
                        .last_index()
                        .and_then(|i| i.checked_add(n + 1))
                        .filter(|i| *i >= 0),
                    Some(n) => Some(n),
                    None => next,
                }
                .ok_or(crate::session::SUBSCRIPT_RANGE)?;
                if !var.integer && concat && var.letter_case.is_none() {
                    let appended = match &mut map {
                        Elements::Dense(values) => usize::try_from(i)
                            .ok()
                            .and_then(|idx| values.get_mut(idx))
                            .is_some_and(|slot| {
                                slot.push_str(value);
                                true
                            }),
                        Elements::Sparse(values) => values.get_mut(&i).is_some_and(|slot| {
                            slot.push_str(value);
                            true
                        }),
                        Elements::Records(rows)
                            if i >= 0 && (i as usize) + 1 == rows.ends.len() =>
                        {
                            rows.text.push_str(value);
                            rows.ends[i as usize] = rows.text.len();
                            true
                        }
                        _ => false,
                    };
                    if appended {
                        next = i.checked_add(1);
                        continue;
                    }
                }
                let value = if var.integer {
                    let old = if concat {
                        match map.get(&i) {
                            None => 0,
                            Some(text) => match Self::plain_decimal(text) {
                                Some(n) => n,
                                None => {
                                    let expression = text.to_owned();
                                    self.initializer_number(
                                        name,
                                        var,
                                        &mut map,
                                        visible,
                                        &expression,
                                        crate::arithmetic::run,
                                    )?
                                }
                            },
                        }
                    } else {
                        0
                    };
                    old.wrapping_add(self.initializer_number(
                        name,
                        var,
                        &mut map,
                        visible,
                        value,
                        crate::arithmetic::run,
                    )?)
                    .to_string()
                } else if concat {
                    map.get(&i).unwrap_or_default().to_owned() + value
                } else {
                    value.clone()
                };
                let value = self.convert_case(value, var.letter_case);
                if let Elements::Dense(values) = &mut map
                    && i == values.len() as i64
                {
                    values.push(value);
                } else {
                    map.insert(i, value);
                }
                next = i.checked_add(1);
            }
            Ok(())
        })();
        var.elements = Some(Rc::new(map));
        *var.scalar_mut() = None;
        var.mark_declared();
        var.array_assigned = true;
        result
    }

    pub(super) fn store_elements(&mut self, name: &str, values: Elements, global: bool) {
        let mut variable = self.declared_variable(name, global).unwrap_or_default();
        if variable.readonly {
            return;
        }
        variable.mark_declared();
        *variable.scalar_mut() = None;
        variable.array_assigned = true;
        variable.elements = Some(Rc::new(values));
        self.store_variable(name, variable, global);
    }

    pub(super) fn declaration_index(
        &mut self,
        name: &str,
        expr: &str,
        global: bool,
        var: &mut Variable,
    ) -> Result<i64, &'static str> {
        if let Some(n) = Self::plain_decimal(expr).or_else(|| {
            crate::word::is_identifier(expr)
                .then(|| self.scalar_decimal(expr))
                .flatten()
        }) {
            return absolute_index(n, || {
                var.elements
                    .as_ref()
                    .and_then(|a| a.last_index())
                    .or_else(|| var.value.as_ref().map(|_| 0))
            })
            .ok_or(crate::session::SUBSCRIPT_RANGE);
        }
        if expr.trim().is_empty() {
            return Err("empty array subscript");
        }
        var.make_array();
        let mut elements = Rc::unwrap_or_clone(var.elements.take().unwrap());
        let visible = !global
            || !self
                .locals
                .iter()
                .any(|scope| scope.variables.contains_key(name));
        let result = self
            .initializer_number(
                name,
                var,
                &mut elements,
                visible,
                crate::arithmetic::numeric_subscript(expr),
                |s, vars| crate::arithmetic::data_index(s, vars),
            )
            .and_then(|n| {
                if n >= 0 {
                    Ok(n)
                } else {
                    elements
                        .last_index()
                        .and_then(|i| i.checked_add(n + 1))
                        .filter(|i| *i >= 0)
                        .ok_or(crate::session::SUBSCRIPT_RANGE)
                }
            });
        var.elements = Some(Rc::new(elements));
        result
    }

    pub fn resolve_index(&self, name: &str, expr: &str) -> Result<i64, &'static str> {
        if expr.trim().is_empty() {
            return Err("empty array subscript");
        }
        if let Some(value) = Self::plain_decimal(expr)
            && value >= 0
        {
            return Ok(value);
        }
        let n = crate::arithmetic::data_index(expr, &mut crate::arithmetic::ReadOnly(self))?;
        self.relative_index(name, n)
    }

    pub(crate) fn resolve_read_index(&self, name: &str, expr: &str) -> Result<i64, &'static str> {
        if expr.trim().is_empty() {
            return Err("empty array subscript");
        }
        if let Some(value) = Self::plain_decimal(expr)
            && value >= 0
        {
            return Ok(value);
        }
        let n = crate::arithmetic::data_index(expr, &mut crate::arithmetic::ReadOnly(self))?;
        self.read_relative_index(name, n)
    }

    pub(crate) fn relative_index(&self, name: &str, n: i64) -> Result<i64, &'static str> {
        absolute_index(n, || self.last_index(name)).ok_or(crate::session::SUBSCRIPT_RANGE)
    }

    pub(crate) fn read_relative_index(&self, name: &str, n: i64) -> Result<i64, &'static str> {
        absolute_index(n, || self.read_last_index(name)).ok_or(crate::session::SUBSCRIPT_RANGE)
    }

    pub(crate) fn has_assigned_value(&self, name: &str) -> bool {
        if self.live_dirstack(name) || self.live_table(name) {
            return true;
        }
        if self.live_pipeline_status(name) {
            return self.pipe_status.first.is_some();
        }
        // A stored binding replaces a special array that was unset, as in
        // `element`. Otherwise the live source decides.
        let stored = self.variables.get(name);
        if let Some(v) = stored.filter(|v| !v.dynamic) {
            return v.value.is_some() || v.array_assigned;
        }
        match name {
            "GROUPS" => return self.active_groups(name),
            "FUNCNAME" => return !self.funcname_unset && self.in_function(),
            "BASH_VERSINFO" => return true,
            _ if Self::call_stack_array(name) => return true,
            _ => {}
        }
        if let Some(v) = stored {
            return v.value.is_some() || v.array_assigned;
        }
        self.inherited_value(name).is_some()
    }

    pub fn read_last_index(&self, name: &str) -> Option<i64> {
        if self.live_dirstack(name) {
            return Some(self.dir_stack.len() as i64);
        }
        if let Some(v) = self.variables.get(name).filter(|v| !v.dynamic) {
            return v.elements.as_ref().and_then(|map| map.last_index());
        }
        let count = if self.live_pipeline_status(name) {
            usize::from(self.pipe_status.first.is_some()) + self.pipe_status.rest.len()
        } else {
            self.implicit_array_len(name)
        };
        count.checked_sub(1).map(|i| i as i64)
    }

    pub fn last_index(&self, name: &str) -> Option<i64> {
        if self.live_dirstack(name) {
            return Some(self.dir_stack.len() as i64);
        }
        if let Some(v) = self.variables.get(name) {
            return match &v.elements {
                Some(map) => map.last_index(),
                None => v.value.as_ref().map(|_| 0),
            };
        }
        let count = if self.live_pipeline_status(name) {
            usize::from(self.pipe_status.first.is_some()) + self.pipe_status.rest.len()
        } else {
            self.implicit_indices_len(name)
        };
        count.checked_sub(1).map(|i| i as i64)
    }

    pub(crate) fn indexed_scalar_decimal(&self, name: &str, index: i64) -> Option<i64> {
        let var = self.variables.get(name)?;
        if var.dynamic || var.nameref {
            return None;
        }
        match var.elements.as_deref()? {
            Elements::Records(rows) => Self::plain_decimal(rows.get(usize::try_from(index).ok()?)?),
            Elements::Dense(values) => {
                Self::plain_decimal(values.get(usize::try_from(index).ok()?)?)
            }
            Elements::Sparse(values) => Self::plain_decimal(values.get(&index)?),
            _ => None,
        }
    }

    pub(crate) fn replace_indexed_decimal(&mut self, name: &str, index: i64, value: i64) -> bool {
        if index < 0
            || !Self::ordinary_assignment(name)
            || Self::builtin_readonly(name)
            || self.protected_array(name)
        {
            return false;
        }
        let Some(var) = self.variables.entries.get_mut(name) else {
            return false;
        };
        if var.dynamic || var.readonly || var.nameref {
            return false;
        }
        // Only an existing indexed element changes. Array shape and export membership stay fixed.
        let Some(elements) = var.elements.as_mut() else {
            return false;
        };
        let mut buffer = itoa::Buffer::new();
        let digits = buffer.format(value);
        let storage = Rc::make_mut(elements);
        // With only a handful of short mutable counters, separate strings
        // have lower arithmetic update cost and little storage overhead.
        if matches!(storage, Elements::Records(r) if r.ends.len() <= 8 && r.text.len() <= 128) {
            storage.make_writable();
        }
        match storage {
            Elements::Records(rows) => {
                if !rows.overwrite(index as usize, digits) {
                    return false;
                }
            }
            Elements::Dense(values) => {
                let Some(slot) = values.get_mut(index as usize) else {
                    return false;
                };
                super::copy_text(slot, digits);
            }
            Elements::Sparse(values) => {
                let Some(slot) = values.get_mut(&index) else {
                    return false;
                };
                super::copy_text(slot, digits);
            }
            Elements::Associative(_) => return false,
        }
        var.array_assigned = true;
        var.mark_declared();
        true
    }

    // Pending values have plain scalar or indexed storage. Special-variable
    // writes take effect only when the command actually installs its prefix.
    pub(super) fn store_expanding_prefix(
        &mut self,
        name: &str,
        index: Option<i64>,
        value: &str,
    ) -> bool {
        if !self
            .variables
            .get(name)
            .is_some_and(|var| var.origin == super::BindingOrigin::ExpandingPrefix)
        {
            return false;
        }
        let var = self.variables.value_mut(name, false).unwrap();
        if let Some(index) = index.or_else(|| var.elements.as_ref().map(|_| 0)) {
            var.make_array().insert(index, value.to_owned());
            var.array_assigned = true;
        } else {
            *var.scalar_mut() = Some(value.to_owned());
        }
        true
    }

    pub(crate) fn assign_existing_indexed(
        &mut self,
        name: &str,
        index: i64,
        value: Cow<'_, str>,
    ) -> bool {
        if self.allexport
            || self.protected_array(name)
            || self.live_dirstack(name)
            || Self::builtin_readonly(name)
        {
            return false;
        }
        let Some(var) = self.variables.get(name) else {
            return false;
        };
        if var.readonly
            || var.nameref
            || var.integer
            || var.dynamic
            || var.revive_dynamic
            || var.exported
            || var.letter_case.is_some()
            || matches!(var.elements.as_deref(), Some(Elements::Associative(_)))
        {
            return false;
        }
        if !self.store_expanding_prefix(name, Some(index), &value) {
            self.store_element(name, index, value);
            self.check_missing_history_size(name);
        }
        true
    }

    // Unlike filling a reader's pending array, an ordinary assignment or
    // unset also rechecks the setting when element zero is absent.
    pub(crate) fn check_missing_history_size(&mut self, name: &str) {
        if name == "HISTSIZE" && self.stored_indexed_element(name, 0) == Some(None) {
            self.unset_history_size(name);
        }
    }

    pub fn assign_element(&mut self, name: &str, index: i64, value: String) {
        if self.store_expanding_prefix(name, Some(index), &value) {
            return;
        }
        if self.protected_array(name) || self.readonly(name) {
            return;
        }
        let value = self.convert_case(value, self.variables.get(name).and_then(|v| v.letter_case));
        if self.live_dirstack(name) {
            if index > 0
                && let Some(i) = self.dir_stack.len().checked_sub(index as usize)
            {
                self.dir_stack[i] = value;
                self.dynamic.observe_dirstack();
            }
            return;
        }
        match self.variables.get(name) {
            None => {
                let mut var = Variable::scalar(self.inherited_value(name), self.is_exported(name));
                var.integer = super::dynamic::integer_attribute(name);
                self.variables.insert(name.into(), var);
            }
            Some(var) if var.revive_dynamic => {
                let initial = if name == "DIRSTACK" {
                    Some(String::new())
                } else {
                    self.inherited_value(name)
                };
                let var = self.variables.value_mut(name, false).unwrap();
                var.revive_dynamic = false;
                *var.scalar_mut() = initial;
            }
            _ => {}
        }
        self.store_element(name, index, Cow::Owned(value));
    }

    fn store_element(&mut self, name: &str, index: i64, value: Cow<'_, str>) {
        let var = self.variables.value_mut(name, false).unwrap();
        var.mark_declared();
        var.array_assigned = true;
        var.make_array().insert_text(index, value);
        if index == 0 {
            self.array_assignment_effects(name);
        } else {
            self.refresh_binding_setting(name);
        }
    }

    pub(super) fn unset_element(&mut self, name: &str, index: i64) {
        if let Some(var) = self.variables.value_mut(name, false) {
            if let Some(array) = var.elements.as_mut().map(Rc::make_mut) {
                array.remove(index);
            } else if index == 0 {
                *var.scalar_mut() = None;
                var.declared = false;
            }
        } else if index == 0 && self.inherited_value(name).is_some() {
            self.variables.insert(name.into(), Variable::default());
        }
        self.refresh_binding_setting(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_edits_move_the_suffix_at_most_once_and_keep_large_strings_movable() {
        let mut rows = Records::default();
        rows.push("abc", None);
        rows.push("tail", None);
        rows.text.shrink_to_fit();
        assert!(!rows.overwrite(0, "longer"));
        rows.text.reserve(128 * 1024);
        assert!(!rows.overwrite(0, &"x".repeat(65537)));
        assert!(rows.overwrite(0, "🌸"));
        assert_eq!(rows.get(1), Some("tail"));
        assert!(rows.overwrite(0, "abcd"));
        assert!(!rows.overwrite(0, ""));
        assert_eq!(rows.get(0), Some("abcd"));
    }

    #[test]
    fn bulk_overwrites_reuse_only_exact_fits() {
        let mut rows = Elements::Dense(vec!["a".repeat(64000)]);
        for size in [64001, 1, 1] {
            rows.insert_record(0, &"b".repeat(size));
            let Elements::Dense(values) = &rows else {
                panic!();
            };
            assert_eq!(values[0].len(), size);
            assert_eq!(values[0].capacity(), size);
        }
    }

    #[test]
    fn overwriting_a_large_final_record_releases_its_excess_capacity() {
        let mut rows = Records::default();
        rows.push("first", None);
        rows.push(&"x".repeat(2 * 1024 * 1024), None);
        assert!(rows.overwrite(1, "終"));
        assert_eq!(rows.values().collect::<Vec<_>>(), ["first", "終"]);
        assert!(rows.text.capacity() < 256 * 1024);
    }

    #[test]
    fn sparse_arrays_survive_scope_changes_and_restore_the_outer_scalar() {
        let mut shell = Session::default();
        shell.assign("a", "outer");
        shell.enter_function(&mut Default::default());
        assert_eq!(
            shell.declare(
                "local",
                &["-a".into(), "a".into()],
                None,
                0,
                &mut Default::default()
            ),
            crate::Flow::Continue(0)
        );
        shell
            .assign_array(
                "a",
                false,
                ArrayItems::Indexed(vec![
                    (
                        Some(Subscript {
                            index: Index::Literal(3),
                            append: false,
                        }),
                        "third".into(),
                    ),
                    (None, "fourth".into()),
                ]),
                false,
            )
            .unwrap();
        shell.assign_target("a[-1]", "last").unwrap();
        assert_eq!(shell.get("a[4]").as_deref(), Some("last"));
        assert_eq!(shell.get("\u{1}a").as_deref(), Some("3\x004"));
        assert_eq!(shell.get("a"), None);
        let saved = shell.save_variables(&["a"]);
        shell.assign_element("a", 3, "changed".into());
        shell.restore(saved);
        assert_eq!(shell.get("a[3]").as_deref(), Some("third"));
        shell.leave_function();
        assert_eq!(shell.get("a").as_deref(), Some("outer"));
    }
}
