use super::*;

impl Session {
    pub fn export(&mut self, args: &[String], bindings: &mut Bindings) -> crate::Flow {
        let mut functions = false;
        let mut remove = false;
        let mut args = args;
        while let Some(opt) = crate::builtins::flags::next(&mut args) {
            for flag in opt[1..].chars() {
                match flag {
                    'n' => remove = true,
                    'f' => functions = true,
                    'p' => {}
                    _ => {
                        diagnostic!("export: unsupported option {opt}");
                        return crate::Flow::Continue(2);
                    }
                }
            }
        }
        if functions {
            let mut status = 0;
            if args.is_empty() {
                let mut out = crate::builtins::listing_stdout("export");
                for name in self.functions.names("") {
                    if self.function_exported(name)
                        && self.functions[name]
                            .print(&mut out, name, self.function_attributes(name))
                            .is_err()
                    {
                        return crate::Flow::Continue(1);
                    }
                }
                if out.flush().is_err() {
                    return crate::Flow::Continue(1);
                }
            } else {
                for name in args {
                    if !remove && name.contains('/') && self.functions.contains_key(name) {
                        diagnostic!("export: {name}: cannot export");
                        status = 1;
                        continue;
                    }
                    if let Err(e) = self.export_function(name, !remove) {
                        diagnostic!("export: {name}: {e}");
                        status = 1;
                    }
                }
            }
            return crate::Flow::Continue(status);
        }
        if args.is_empty() {
            return crate::Flow::Continue(self.list_exported().map_or(1, |()| 0));
        }
        let mut status = 0;
        for arg in args {
            let (key, value) = arg
                .split_once('=')
                .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
            let (name, append) = if value.is_some() {
                key.strip_suffix('+').map_or((key, false), |k| (k, true))
            } else {
                (key, false)
            };
            if !is_identifier(name) {
                diagnostic!("export: {arg}: invalid identifier");
                status = 1;
                continue;
            }
            let resolved = match self.reference_name(name) {
                Ok(resolved) => resolved,
                Err(e) => {
                    diagnostic!("export: {name}: {e}");
                    status = 1;
                    continue;
                }
            };
            let target = resolved.as_ref();
            // An array element assignment uses its resolved subscript. The
            // export attribute itself belongs to the array variable.
            let element = array::subscript(target);
            let name = element.map_or(target, |(base, _)| base);
            let append = append && !bindings.variables.contains_key(name);
            let readonly = self.readonly(name);
            if readonly && value.is_some() {
                if !remove && let Some(var) = self.variables.get_mut(name) {
                    var.exported = true;
                }
                diagnostic!("export: {name}: readonly variable");
                status = 1;
                continue;
            }
            if name == "PATH" && value.is_some() {
                self.hashes.clear();
            }
            if let Some(text) = value {
                // Resolve a nameref's stored subscript before reading the old
                // value or evaluating an integer RHS. Either can change it.
                let slot = if let Some((base, expr)) = element {
                    match crate::expansion::AssignmentElement::stored(base, expr, self)
                        .and_then(|slot| slot.ok_or("bad array subscript"))
                    {
                        Ok(slot) => Some(slot),
                        Err(error) => {
                            diagnostic!("export: {target}: {error}");
                            status = 1;
                            continue;
                        }
                    }
                } else {
                    None
                };
                let appended = append
                    && if let Some(slot) = slot.as_ref() {
                        slot.append_text(self, text)
                    } else {
                        Self::ordinary_assignment(name)
                            && !name.starts_with("LC_")
                            && name != "LANG"
                            && self
                                .variables
                                .value_mut(name, self.allexport || !remove)
                                .is_some_and(|var| {
                                    !var.dynamic
                                        && !var.nameref
                                        && !var.readonly
                                        && !var.integer
                                        && var.letter_case.is_none()
                                        && var.elements.is_none()
                                        && var.origin != super::BindingOrigin::CommandPrefix
                                        && var.append_scalar(text, self.allexport || !remove)
                                })
                    };
                if !appended {
                    let old = if append {
                        slot.as_ref()
                            .map_or_else(|| self.get(name), |slot| slot.value(self))
                    } else {
                        None
                    };
                    let value = if self.integer(name)
                        && (append || slot.is_some() || !self.live_text_setter(name))
                    {
                        match self.integer_value(old.as_deref(), text, append) {
                            Ok(number) => Cow::Owned(number),
                            Err(error) => {
                                let operand = if slot.is_some() { text } else { name };
                                diagnostic!("export: {operand}: {error}");
                                return crate::Flow::Discard(1);
                            }
                        }
                    } else if append {
                        Cow::Owned(old.unwrap_or_default() + text)
                    } else {
                        Cow::Borrowed(text)
                    };
                    if let Some(slot) = slot {
                        if let Err(error) = slot.store(self, value.into_owned()) {
                            diagnostic!("export: {target}: {error}");
                            status = 1;
                            continue;
                        }
                    } else {
                        self.assign_value(name, value);
                    }
                }
            }
            // Export takes a snapshot. Launching successive child processes
            // must not advance the random sequence on behalf of the parent.
            let snapshot = self
                .variables
                .get(name)
                .filter(|var| var.dynamic)
                .and_then(|_| self.dynamic_number(name));
            if let Some(var) = self.variables.get_mut(name) {
                if let Some(number) = snapshot {
                    *var.scalar_mut() = Some(number.to_string());
                }
                var.exported = !remove;
                if !remove {
                    var.mark_declared();
                }
            } else {
                let mut var = match self.declared_variable(name, false) {
                    Some(var) => var,
                    None if remove => continue,
                    None => Default::default(),
                };
                var.exported = !remove;
                var.mark_declared();
                self.variables.insert(name.into(), var);
            }
            if !remove {
                match self.promote_prefix_attribute(name, bindings, false) {
                    Ok(false) if value.is_some() => status = 1,
                    Ok(_) => {}
                    Err(error) => {
                        error.report("export: ");
                        return error.flow(self);
                    }
                }
            }
        }
        crate::Flow::Continue(status)
    }

    fn list_exported(&self) -> io::Result<()> {
        let inherited = self.listed_environment();
        let mut names: Vec<_> = inherited
            .keys()
            .filter_map(|key| key.to_str())
            .filter(|&name| name != "_" && is_identifier(name))
            .collect();
        names.extend(["PWD", "OLDPWD"]);
        names.extend(
            self.variables
                .iter()
                .filter_map(|(key, var)| var.exported.then_some(key.as_ref())),
        );
        names.sort_unstable();
        names.dedup();
        let mut out = crate::builtins::listing_stdout("export");
        let command = self.posix.then_some("export");
        let locale = self.character_locale();
        for name in names {
            if let Some(var) = self.variables.get(name) {
                if !var.exported {
                    continue;
                }
                if matches!(name, "BASHOPTS" | "SHELLOPTS") {
                    let current = self.declared_variable(name, false).unwrap();
                    print_attribute(&mut out, name, &current, command, locale)?;
                } else {
                    print_attribute(&mut out, name, var, command, locale)?;
                }
                continue;
            }
            write!(out, "{} {name}", command.unwrap_or("declare -x"))?;
            let pwd;
            let value = if name == "PWD" {
                pwd = self.get("PWD");
                pwd.as_deref()
            } else {
                inherited
                    .get(std::ffi::OsStr::new(name))
                    .and_then(|v| v.to_str())
            };
            if let Some(value) = value {
                out.write_all(b"=")?;
                super::format::print_value(&mut out, value, locale)?;
            }
            writeln!(out)?;
        }
        out.flush()
    }

    pub(super) fn unset_history_size(&mut self, name: &str) {
        if name == "HISTSIZE" {
            self.load_initial_history();
            self.history_capacity = Some(usize::MAX);
        }
    }

    pub(crate) fn unset_variable(&mut self, name: &str) {
        if Self::builtin_readonly(name) || self.variables.get(name).is_some_and(|v| v.readonly) {
            return;
        }
        self.unset_history_size(name);
        if name == "OPTIND" {
            self.opt_offset = 0;
        }
        if name == "PATH" {
            self.hashes.clear();
        }
        let scope_index = self
            .locals
            .iter()
            .rposition(|scope| scope.variables.contains_key(name));
        if scope_index.is_none() {
            if name == "COMP_WORDBREAKS" {
                self.word_breaks_unset = true;
                self.word_breaks = None;
            }
            if name == "GROUPS" {
                self.groups_unset = true;
            }
            if name == "BASH_ARGV0" {
                self.argv0_unset = true;
            }
            if name == "FUNCNAME" {
                self.funcname_unset = true;
            }
        }
        let current = self.variables.get(name);
        if current
            .is_some_and(|v| v.exported && v.value.as_ref().is_some_and(|s| s.len() > 256 * 1024))
        {
            self.external_env.get_mut().take();
            self.external_command_env.get_mut().take();
        }
        if let Some(index) = scope_index
            && (current.is_some_and(|v| v.origin == super::BindingOrigin::CommandPrefix)
                || !self.shopt.localvar_unset && index + 1 < self.locals.len())
        {
            // Unsetting a caller's local exposes the binding it was shadowing.
            let scope = &mut self.locals[index];
            let removed = scope.variables.remove(name);
            if name == "OPTIND"
                && let Some(offset) = scope.opt_offset.take()
            {
                self.opt_offset = offset;
            }
            self.bump_env_scope();
            if let Some(original) = removed.flatten() {
                self.variables.insert(name.into(), original);
            } else {
                self.variables.remove(name);
            }
            self.refresh_binding_setting(name);
            return;
        }
        let declared =
            scope_index.is_some_and(|i| self.shopt.localvar_unset || i + 1 == self.locals.len());
        // Unset clears a local's attributes. A local made from a command
        // prefix keeps export for the next assignment, without exposing the
        // value of the previously shadowed binding.
        let exported = declared
            && current
                .is_some_and(|v| v.exported && v.origin == super::BindingOrigin::LocalFromPrefix);
        let revive_dynamic = declared && current.is_some_and(|v| v.dynamic || v.revive_dynamic);
        // A global needs an empty binding only to mask an inherited or
        // synthesized value. Local declarations still shadow their callers.
        if declared
            || matches!(name, "BASH_EXECUTION_STRING" | "COMP_WORDBREAKS")
            || self
                .variables
                .inherited_variable_names()
                .binary_search_by(|key| key.as_ref().cmp(name))
                .is_ok()
        {
            self.variables.insert(
                name.into(),
                Variable {
                    declared,
                    revive_dynamic,
                    exported,
                    ..Variable::default()
                },
            );
        } else {
            self.variables.remove(name);
        }
        self.refresh_binding_setting(name);
    }

    pub fn unset(&mut self, args: &[String], marked: &[usize]) -> crate::Flow {
        let mut args = args;
        let mut literal_ref = false;
        let mut functions_only = false;
        let mut variables_only = false;
        while let Some(opt) = crate::builtins::flags::next(&mut args) {
            for flag in opt[1..].chars() {
                match flag {
                    'n' => literal_ref = true,
                    'v' => variables_only = true,
                    'f' => functions_only = true,
                    _ => {
                        diagnostic!("unset: unsupported option {opt}");
                        return crate::Flow::Continue(2);
                    }
                }
            }
        }
        if functions_only && variables_only {
            diagnostic!("unset: cannot combine -f and -v");
            return crate::Flow::Continue(1);
        }
        let mut cursor = 0;
        self.unset_operands(
            args.iter().enumerate().map(|(i, arg)| {
                let target = args.len() - i - 1;
                while cursor < marked.len() && marked[cursor] > target {
                    cursor += 1;
                }
                let is_marked = cursor < marked.len() && marked[cursor] == target;
                (arg.as_str(), is_marked)
            }),
            literal_ref,
            functions_only,
            variables_only,
        )
    }

    pub(crate) fn prepare_wait_target(&mut self, name: &str) -> Result<(), &'static str> {
        if !self.valid_output_target(name) {
            return Err("not a valid identifier");
        }
        // Bash unbinds a variable by name. An explicit subscript belongs only
        // to the later PID assignment, even when the element already exists.
        if array::subscript(name).is_some() {
            return Ok(());
        }
        let resolved = self.reference_name(name)?;
        let target = if resolved != name
            && (array::subscript(&resolved).is_some()
                || !self.variables.get(resolved.as_ref()).map_or_else(
                    || self.declared_variable(&resolved, false).is_some(),
                    |v| v.declared,
                )) {
            // A nameref without a variable-table binding is itself unset.
            name
        } else {
            resolved.as_ref()
        };
        if Self::builtin_readonly(target) || self.variables.get(target).is_some_and(|v| v.readonly)
        {
            return Err("cannot unset: readonly variable");
        }
        if Self::call_stack_array(target) {
            return Err("cannot unset");
        }
        self.unset_variable(target);
        Ok(())
    }

    fn unset_operands<'a>(
        &mut self,
        args: impl Iterator<Item = (&'a str, bool)>,
        literal_ref: bool,
        functions_only: bool,
        variables_only: bool,
    ) -> crate::Flow {
        let mut status = 0;
        for (original, expanded) in args {
            if literal_ref && !functions_only && !self.is_nameref(original) {
                continue;
            }
            let resolved;
            let name: &str = if literal_ref || functions_only {
                original
            } else {
                match self.reference_name(original) {
                    Ok(Cow::Owned(n)) => {
                        resolved = n;
                        &resolved
                    }
                    Ok(_) => original,
                    Err("circular name reference") => {
                        diagnostic!("warning: {original}: circular name reference");
                        original
                    }
                    Err(error) => {
                        diagnostic!("unset: {original}: {error}");
                        status = 1;
                        continue;
                    }
                }
            };
            let subscript = array::subscript(name);
            if variables_only && !is_identifier(subscript.map_or(name, |(base, _)| base)) {
                diagnostic!("unset: {original}: not a valid identifier");
                status = 1;
                continue;
            }
            let base = subscript.map_or(name, |(base, _)| base);
            if !functions_only && Self::call_stack_array(base) {
                diagnostic!("unset: {base}: cannot unset");
                status = 1;
                continue;
            }
            if !functions_only
                && (Self::builtin_readonly(base)
                    || self.variables.get(base).is_some_and(|v| v.readonly))
            {
                diagnostic!("unset: {base}: readonly variable");
                status = 1;
                continue;
            }
            let resolve_function = functions_only
                || !variables_only
                    && (subscript.is_none() || self.readonly_functions.contains(name))
                    && self.variables.get(name).map_or_else(
                        || {
                            self.declared_variable(name, false)
                                .is_none_or(|v| !v.declared)
                        },
                        |var| !var.declared,
                    );
            if resolve_function && self.readonly_functions.contains(name) {
                diagnostic!("unset: {name}: readonly function");
                status = 1;
                continue;
            }
            if !functions_only && let Some((base, index)) = subscript {
                if self.active_groups(base) && self.variables.get(base).is_none_or(|v| v.dynamic) {
                    // The first removal turns the OS group list into a sparse
                    // snapshot. Subsequent reads must see the removed indices.
                    let mut var = self.declared_variable(base, false).unwrap();
                    var.dynamic = false;
                    self.variables.insert(base.into(), var);
                }
                if matches!(index, "*" | "@") && self.stored_array(base) {
                    if self.shopt.compat <= 51 {
                        self.unset_variable(base);
                        continue;
                    }
                    if !self.is_associative(base) {
                        if let Some(var) = self.variables.get_mut(base) {
                            var.elements = Some(Rc::new(array::Elements::Dense(Vec::new())));
                        }
                        self.unset_history_size(base);
                        self.refresh_binding_setting(base);
                        continue;
                    }
                }
                if self.is_associative(base) {
                    if (expanded || self.shopt.array_expand_once) && !index.is_empty() {
                        self.remove_key(base, index);
                        continue;
                    }
                    match crate::arithmetic::data_key(index, self) {
                        Ok(key) => self.remove_key(base, &key),
                        Err(e) => {
                            diagnostic!("unset: {e}");
                            status = 1;
                        }
                    }
                    continue;
                }
                let variable = self.variables.get(base);
                if variable.is_some_and(|v| v.nameref && v.value.is_none()) {
                    continue;
                }
                let array = variable.is_some_and(|v| v.elements.is_some());
                if !array
                    && !variable.map_or_else(
                        || self.inherited_value(base).is_some() || Self::inherited_non_utf8(base),
                        |v| v.declared,
                    )
                {
                    continue;
                }
                if !array && matches!(index, "*" | "@") {
                    diagnostic!("unset: {base}: not an array variable");
                    status = 1;
                    continue;
                }
                let i = if expanded {
                    // One shell expansion already produced this numeric expression.
                    match crate::arithmetic::with_variables(index, self) {
                        Ok(i) => i,
                        Err(e) => {
                            let e = e.error(index, self, true);
                            e.report("unset: ");
                            if self.command_string && self.source_depth == 0 && !self.interactive {
                                return crate::Flow::Exit(1);
                            }
                            return e.flow(self);
                        }
                    }
                } else {
                    match crate::arithmetic::data_index(index, self) {
                        Ok(i) => i,
                        Err(e) => {
                            diagnostic!("unset: {e}");
                            if e == "invalid indirect array subscript" {
                                status = 1;
                                continue;
                            }
                            return crate::Flow::Discard(1);
                        }
                    }
                };
                if !array && i != 0 {
                    diagnostic!("unset: {base}: not an array variable");
                    status = 1;
                } else if !array {
                    self.unset_variable(base);
                } else if let Ok(element) = self.relative_index(base, i) {
                    self.unset_element(base, element);
                    if element == 0 {
                        self.unset_history_size(base);
                    }
                } else {
                    diagnostic!("unset: [{index}]: bad array subscript");
                    status = 1;
                }
                continue;
            }
            if resolve_function {
                self.forget_function(name);
            }
            if !functions_only && is_identifier(name) {
                self.unset_variable(name);
            }
        }
        crate::Flow::Continue(status)
    }
}
