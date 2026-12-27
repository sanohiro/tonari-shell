use std::borrow::Cow;
use std::io::Write;
use std::rc::Rc;

use super::{LetterCase, Session, Variable, is_identifier, print_attribute};

#[derive(Default)]
struct Options {
    listing_attributes: u32,
    print: bool,
    nameref: Option<bool>,
    array: bool,
    remove_array: bool,
    remove_associative: bool,
    associative: bool,
    functions: bool,
    traced: Option<bool>,
    function_names: bool,
    readonly: Option<bool>,
    global: bool,
    integer: Option<bool>,
    capitalize: Option<bool>,
    lower: Option<bool>,
    upper: Option<bool>,
    inherit: bool,
    exported: Option<bool>,
}

#[derive(Clone, Copy, Default)]
struct ListingFilter {
    attributes: u32,
    indexed: bool,
    associative: bool,
}

impl ListingFilter {
    const fn bit(flag: u8) -> u32 {
        1 << (flag.to_ascii_lowercase() - b'a')
    }

    fn new(flags: &Options) -> Self {
        Self {
            attributes: flags.listing_attributes,
            indexed: flags.array,
            associative: flags.associative,
        }
    }

    fn matches(self, var: &Variable, array: bool, assoc: bool) -> bool {
        var.declared
            && (!self.indexed || array && !assoc)
            && (!self.associative || assoc)
            && (self.attributes == 0
                || var
                    .attribute_flags()
                    .any(|flag| self.attributes & Self::bit(flag) != 0))
    }
}

fn declare_functions(
    session: &mut Session,
    command: &str,
    operands: &[String],
    flags: &Options,
    readonly: bool,
) -> crate::Flow {
    if operands.is_empty() {
        let mut out = crate::builtins::listing_stdout(command);
        for name in session.functions.names("") {
            let attr = session.function_attributes(name);
            if flags.listing_attributes != 0
                && !attr
                    .bytes()
                    .any(|c| flags.listing_attributes & ListingFilter::bit(c) != 0)
            {
                continue;
            }
            if !flags.function_names {
                if session.functions[name].print(&mut out, name, attr).is_err() {
                    return crate::Flow::Continue(1);
                }
                continue;
            }
            if writeln!(out, "declare -{attr} {name}").is_err() {
                return crate::execute::Flow::Continue(1);
            }
        }
        return crate::Flow::Continue(u8::from(out.flush().is_err()));
    }
    let mut out = crate::builtins::stdout_for(command);
    let mut status = 0;
    for name in operands {
        if !session.functions.contains_key(name) {
            if matches!(command, "declare" | "typeset")
                && name
                    .split_once('=')
                    .is_some_and(|(lhs, _)| is_identifier(lhs))
            {
                diagnostic!("{command}: cannot use `-f' to make functions");
            } else if readonly {
                diagnostic!("{command}: {name}: not a function");
            }
            status = 1;
            continue;
        }
        if let Some(on) = flags.traced {
            if on {
                session.traced_functions.insert(name.clone());
            } else {
                session.traced_functions.remove(name);
            }
        }
        if let Some(on) = flags.exported
            && session.export_function(name, on).is_err()
        {
            status = 1;
        }
        if let Some(on) = flags.readonly {
            if on {
                session.readonly_functions.insert(name.clone());
            } else if session.readonly_functions.contains(name) {
                diagnostic!("{command}: {name}: readonly function");
                status = 1;
            }
        }
        if flags.traced.is_some() || flags.exported.is_some() || flags.readonly.is_some() {
            continue;
        }
        if flags.function_names && !flags.print && session.shopt.extdebug {
            let function = &session.functions[name];
            let source = if function.source.is_empty() {
                "environment"
            } else {
                &function.source
            };
            if writeln!(
                out,
                "{name} {} {source}",
                function.definition.declaration_line
            )
            .is_err()
            {
                return crate::Flow::Continue(1);
            }
            continue;
        }
        let line = if flags.print {
            format!("declare -{} ", session.function_attributes(name))
        } else {
            String::new()
        };
        if !flags.function_names && session.print_function(&mut out, name, flags.print).is_err() {
            return crate::Flow::Continue(1);
        }
        if flags.function_names && writeln!(out, "{line}{name}").is_err() {
            return crate::execute::Flow::Continue(1);
        }
    }
    crate::execute::Flow::Continue(out.flush().map_or(1, |()| status))
}

impl Options {
    fn changes_target(&self) -> bool {
        self.integer.is_some()
            || self.lower.is_some()
            || self.upper.is_some()
            || self.capitalize.is_some()
            || self.exported.is_some()
            || self.readonly.is_some()
            || self.traced.is_some()
            || self.array
            || self.associative
            || self.remove_array
            || self.remove_associative
    }

    fn apply_value_attributes(
        &self,
        var: &mut Variable,
        subscript: bool,
        may_create_array: bool,
    ) -> Result<(), &'static str> {
        let case_flags = [
            (LetterCase::Capitalize, self.capitalize),
            (LetterCase::Lower, self.lower),
            (LetterCase::Upper, self.upper),
        ];
        let mut enabled = case_flags
            .iter()
            .filter_map(|&(mode, on)| (on == Some(true)).then_some(mode));
        if let Some(mode) = enabled.next() {
            var.letter_case = enabled.next().is_none().then_some(mode);
        } else if case_flags
            .iter()
            .any(|&(mode, on)| on == Some(false) && var.letter_case == Some(mode))
        {
            var.letter_case = None;
        }
        if let Some(traced) = self.traced {
            var.traced = traced;
        }
        if let Some(integer) = self.integer {
            var.integer = integer;
        }
        // Converting an inherited scalar (including local -I) assigns
        // element zero even if the script cannot read its bytes as text.
        if var.inherited_bytes && may_create_array && (self.array || self.associative || subscript)
        {
            var.array_assigned = true;
        }
        if self.associative && may_create_array && var.associative().is_none() {
            var.make_associative()?;
        }
        if self.remove_array && var.elements.is_some() && var.associative().is_none()
            || self.remove_associative && var.associative().is_some()
        {
            return Err("cannot destroy array variables in this way");
        }
        if self.array && may_create_array && var.associative().is_some() {
            return Err("cannot convert associative to indexed array");
        }
        if (self.array || subscript && !self.associative && var.associative().is_none())
            && may_create_array
            && (var.elements.is_none() || var.value.is_some())
        {
            var.make_array();
        }
        Ok(())
    }

    fn parse<'a>(
        command: &str,
        mut operands: &'a [String],
        initializing: bool,
    ) -> Result<(Self, &'a [String]), ()> {
        let readonly = !initializing && command == "readonly";
        let exporting = !initializing && command == "export";
        let attribute = readonly || exporting;
        let mut flags = Options {
            listing_attributes: if readonly {
                ListingFilter::bit(b'r')
            } else if exporting {
                ListingFilter::bit(b'x')
            } else {
                0
            },
            readonly: readonly.then_some(true),
            exported: exporting.then_some(true),
            ..Options::default()
        };
        while let Some((option, rest)) = operands.split_first() {
            if option == "--" {
                operands = rest;
                break;
            }
            if option.len() < 2 || !option.starts_with(['-', '+']) {
                break;
            }
            let on = option.starts_with('-');
            if attribute && !on {
                break;
            }
            for c in option[1..].chars() {
                if initializing
                    && !(matches!(c, 'i' | 'l' | 'u' | 'c')
                        || on && matches!(c, 'a' | 'A' | 'I' | 'g'))
                {
                    continue;
                }
                if attribute && !(matches!(c, 'a' | 'A' | 'f' | 'p') || exporting && c == 'n') {
                    diagnostic!("{command}: {option}: unsupported option");
                    return Err(());
                }
                let scalar = match c {
                    'r' => Some(&mut flags.readonly),
                    'x' => Some(&mut flags.exported),
                    'i' => Some(&mut flags.integer),
                    'n' if !exporting => Some(&mut flags.nameref),
                    't' => Some(&mut flags.traced),
                    'l' => Some(&mut flags.lower),
                    'u' => Some(&mut flags.upper),
                    'c' => Some(&mut flags.capitalize),
                    _ => None,
                };
                if let Some(setting) = scalar {
                    if on {
                        flags.listing_attributes |= ListingFilter::bit(c as u8);
                    }
                    // Bash applies enabled attributes before all removals.
                    *setting = Some(on && *setting != Some(false));
                    continue;
                }
                match c {
                    'a' if on => flags.array = true,
                    'a' => flags.remove_array = true,
                    'A' if !on => flags.remove_associative = true,
                    'A' if on => flags.associative = true,
                    'F' => {
                        flags.functions = true;
                        flags.function_names = true;
                    }
                    'f' => flags.functions = true,
                    'g' => flags.global = on,
                    'n' if exporting => flags.exported = Some(false),
                    'I' => flags.inherit = on,
                    'p' => flags.print = true,
                    _ => {
                        diagnostic!("{command}: {option}: unsupported option");
                        return Err(());
                    }
                }
            }
            operands = rest;
        }
        if flags.array && flags.associative {
            if !initializing && !attribute {
                diagnostic!("{command}: -a: invalid option");
                return Err(());
            }
            if initializing {
                flags.array = false;
            } else if !operands.is_empty() {
                // Attribute builtins prefer indexed arrays when assigning an operand.
                // Without operands both requested filters apply to the listing.
                flags.associative = false;
            }
        }
        Ok((flags, operands))
    }
}

fn print_variables(
    session: &mut Session,
    command: &str,
    operands: &[String],
    flags: &Options,
) -> crate::Flow {
    let locale = session.character_locale();
    let local = command == "local";
    let attribute = matches!(command, "readonly" | "export");
    if operands.is_empty()
        && !local
        && !flags.print
        && flags.listing_attributes == 0
        && !flags.array
        && !flags.associative
    {
        return crate::execute::Flow::Continue(session.set(&mut Vec::new()));
    }
    let local_scope = local.then(|| {
        session
            .locals
            .iter()
            .rev()
            .find(|scope| !scope.temporary)
            .expect("function scope")
    });
    let visible_local = |name: &str| {
        local_scope.is_none_or(|scope| {
            scope.variables.contains_key(name)
                && !session
                    .variables
                    .get(name)
                    .is_some_and(|v| v.origin == super::BindingOrigin::CommandPrefix)
        })
    };
    const INLINE_OUTPUT: usize = 256;
    if let [name] = operands
        && name != "-"
        && visible_local(name)
        && !matches!(name.as_str(), "BASHOPTS" | "SHELLOPTS")
        && let Some(var) = session.variables.get(name.as_str())
        && var.declared
        && !var.dynamic
        && var.elements.is_none()
        && name.len() + var.value.as_ref().map_or(0, String::len) < INLINE_OUTPUT
    {
        let mut buf = [0; INLINE_OUTPUT];
        let mut dest = &mut buf[..];
        if print_attribute(
            &mut dest,
            name,
            var,
            (attribute && session.posix).then_some(command),
            locale,
        )
        .is_ok()
        {
            let used = INLINE_OUTPUT - dest.len();
            return crate::Flow::Continue(crate::builtins::write_stdout_for(command, &buf[..used]));
        }
    }
    let mut out = crate::builtins::listing_stdout(command);
    let mut status = 0;
    if local
        && operands.is_empty()
        && local_scope.is_some_and(|s| s.set_options.is_some())
        && writeln!(out, "local -").is_err()
    {
        return crate::Flow::Continue(1);
    }
    let filter = if local {
        ListingFilter::default()
    } else {
        ListingFilter::new(flags)
    };
    let names = if !operands.is_empty() {
        Vec::new()
    } else if let Some(scope) = local_scope {
        let mut names: Vec<_> = scope
            .variables
            .keys()
            .map(String::as_str)
            .filter(|name| visible_local(name))
            .collect();
        names.sort_unstable();
        names
    } else if filter.attributes == ListingFilter::bit(b'r') {
        // Inherited environment strings cannot carry a readonly attribute.
        let mut names: Vec<_> =
            Session::BUILTIN_READONLY
                .into_iter()
                .filter(|name| !session.variables.contains_key(*name))
                .chain(session.variables.iter().filter_map(|(key, var)| {
                    (var.declared && var.readonly).then_some(key.as_ref())
                }))
                .collect();
        names.sort_unstable();
        names
    } else {
        session.visible_names("", super::NameList::Declared)
    };
    let all = operands.is_empty().then_some(filter);
    for name in names.into_iter().chain(operands.iter().map(String::as_str)) {
        if name == "-"
            && session
                .locals
                .iter()
                .rev()
                .filter(|scope| !scope.temporary)
                .take(if local { 1 } else { usize::MAX })
                .any(|scope| scope.set_options.is_some())
        {
            if writeln!(out, "{}", if local { "local -" } else { "declare -- -" }).is_err() {
                return crate::Flow::Continue(1);
            }
            continue;
        }
        let listed = visible_local(name);
        let variable = listed
            .then(|| session.declaration(name, false, all))
            .flatten();
        if let Some(var) = variable.filter(|v| v.declared) {
            if print_attribute(
                &mut out,
                name,
                &var,
                (attribute && session.posix).then_some(command),
                locale,
            )
            .is_err()
            {
                return crate::execute::Flow::Continue(1);
            }
        } else if !operands.is_empty() {
            if out.flush().is_err() {
                return crate::Flow::Continue(1);
            }
            diagnostic!("{command}: {name}: not found");
            status = 1;
        }
    }
    crate::Flow::Continue(out.flush().map_or(1, |()| status))
}

fn declaration_operand(arg: &str) -> (&str, Option<&str>, bool) {
    let separator = arg.find(['[', '=']).and_then(|i| {
        if arg.as_bytes()[i] == b'=' {
            return Some(i);
        }
        let end = crate::parser::index_end(&arg[i..]).ok()? + i;
        arg[end..].find('=').map(|at| at + end)
    });
    let (name, value) = separator.map_or((arg, None), |at| (&arg[..at], Some(&arg[at + 1..])));
    let append = value.is_some() && name.ends_with('+');
    let name = if append {
        &name[..name.len() - 1]
    } else {
        name
    };
    (name, value, append)
}

#[inline(never)]
// Assign one expanded word. Compound initializers have separate partial-commit rules.
fn assign_value(
    session: &mut Session,
    var: &mut Variable,
    name: &str,
    subscript: Option<&str>,
    text: &str,
    append: bool,
    global: bool,
) -> Result<(), crate::expansion::Error> {
    if var.dynamic
        && !append
        && var.elements.is_none()
        && subscript.is_none()
        && Session::listed_dynamic_text(name)
    {
        session.assign_special_scalar(name, text);
        *var.scalar_mut() = Some(text.into());
        return Ok(());
    }
    let assoc_key = if var.associative().is_some() {
        Some(match subscript {
            Some(expr) => session.subscript_key(expr)?,
            None => "0".into(),
        })
    } else {
        None
    };
    let index = if let Some(expr) = subscript
        && assoc_key.is_none()
    {
        match session.declaration_index(name, expr, global, var) {
            Ok(i) => i,
            Err(crate::session::SUBSCRIPT_RANGE) => {
                if var.elements.is_none() {
                    var.make_array();
                    var.array_assigned = true;
                }
                return Err(crate::expansion::Error::from("bad array subscript")
                    .in_expression(&format!("{name}[{expr}]")));
            }
            Err(error) => return Err(crate::expansion::Error::discard(error).in_expression(expr)),
        }
    } else {
        0
    };
    let old = if let Some(key) = &assoc_key {
        var.associative().and_then(|map| map.get(key))
    } else {
        var.elements
            .as_ref()
            .and_then(|a| a.get(&index))
            .or(var.value.as_deref())
    };
    let text = if var.integer
        && (var.elements.is_some() || subscript.is_some())
        && (Session::plain_decimal(text).is_none()
            || append && old.is_some_and(|s| Session::plain_decimal(s).is_none()))
    {
        let lhs = append.then(|| old.unwrap_or("0").to_owned());
        if var.elements.is_none() {
            var.make_array();
        }
        session
            .array_integer(name, var, global, lhs.as_deref(), text)
            .map_err(|e| crate::expansion::Error::discard(e).in_expression(text))?
    } else if var.integer {
        session
            .integer_value(old, text, append)
            .map_err(|error| crate::expansion::Error::discard(error).in_expression(text))?
    } else if append {
        old.unwrap_or_default().to_owned() + text
    } else {
        text.into()
    };
    let text = session.convert_case(text, var.letter_case);
    if var.nameref && !Session::valid_reference_target(&text) {
        return Err(crate::expansion::Error::from("invalid name reference").in_expression(name));
    }
    if name == "OPTIND" {
        session.opt_offset = 0;
    }
    // All fallible expansion and checks are complete. A subscript may have
    // inspected or modified the live binding during evaluation.
    session.detach_array(name, global, var);
    if subscript.is_some() && assoc_key.is_none() && var.elements.is_none() {
        var.make_array();
    }
    if let Some(key) = assoc_key {
        if var.dynamic && session.live_table(name) {
            session.assign_key(name, key, text)?;
            return Ok(());
        }
        var.make_associative().unwrap().insert(key, text);
        var.array_assigned = true;
    } else if let Some(array) = var.elements.as_mut().map(Rc::make_mut) {
        array.insert(index, text);
        var.array_assigned = true;
    } else {
        if var.dynamic {
            session.assign_special_scalar(name, &text);
        }
        *var.scalar_mut() = Some(text);
    }
    // A declaration can change attributes without assigning its scalar value.
    if subscript.is_none() {
        var.unwritten_redirect_ifs = false;
    }
    Ok(())
}

impl Session {
    pub fn declare(
        &mut self,
        command: &str,
        operands: &[String],
        array: Option<(bool, &super::array::ArrayItems, &[String])>,
        previous_status: u8,
        bindings: &mut super::Bindings,
    ) -> crate::execute::Flow {
        let total_args = operands.len();
        let readonly = command == "readonly";
        let exporting = command == "export";
        let attribute = readonly || exporting;
        let local = command == "local";
        // Syntactic compound operands are initialized during word expansion.
        // The later builtin invocation applies the remaining flags to bare names.
        if local && self.function_depth == 0 && array.is_none() {
            diagnostic!("local: can only be used in a function");
            return crate::execute::Flow::Continue(1);
        }
        let options = array.map_or(operands, |(_, _, options)| options);
        let Ok((flags, remaining)) = Options::parse(command, options, array.is_some()) else {
            return crate::Flow::Continue(2);
        };
        let operands = if array.is_some() {
            &operands[operands.len() - 1..]
        } else {
            remaining
        };
        if flags.functions {
            if attribute && operands.is_empty() && (flags.array || flags.associative) {
                return crate::Flow::Continue(0);
            }
            return declare_functions(self, command, operands, &flags, readonly);
        }
        if operands.is_empty() || flags.print && !attribute {
            return print_variables(self, command, operands, &flags);
        }
        let mut status = 0;
        if local
            && operands.len() >= 8
            && let Some(scope) = self.locals.last_mut().filter(|s| !s.temporary)
        {
            scope
                .variables
                .reserve(operands.len().saturating_sub(scope.variables.len()));
        }
        for arg in operands {
            if local && arg == "-" {
                self.save_local_options();
                continue;
            }
            let (name, value, append) = declaration_operand(arg);
            let assigns = !attribute || value.is_some() || array.is_some();
            let base = super::array::subscript(name).map_or(name, |(base, _)| base);
            let plain_attribute = attribute && !flags.array && !flags.associative;
            let append = append && (!plain_attribute || !bindings.variables.contains_key(base));
            if flags.global
                && let Some(previous) = bindings.variables.remove(base)
            {
                if let Some(var) = previous {
                    self.variables.insert(base.into(), var);
                } else {
                    self.variables.remove(base);
                }
            }
            let scope_for = |shell: &Session, name: &str| {
                let scope = shell.declaration_scope(name);
                let fresh = !attribute
                    && !flags.global
                    && scope.is_some_and(|i| !shell.locals[i].variables.contains_key(name));
                (scope, fresh)
            };
            let (base_scope, creates_local) = scope_for(self, base);
            let mut remove_reference = None;
            let resolved;
            let explicit_ref_element = !attribute
                && value.is_some()
                && base != name
                && flags.nameref.is_none()
                && self
                    .scoped_variable(base, flags.global)
                    .is_some_and(|v| v.nameref);
            let name = if !explicit_ref_element
                && !creates_local
                && (flags.nameref.is_none()
                    || flags.nameref == Some(false)
                        && (flags.global || base_scope.is_none())
                        && (value.is_some() || array.is_some() || flags.changes_target()))
                && self.has_namerefs
            {
                match self.scoped_reference_name(name, flags.global) {
                    Ok(target) => {
                        if target != name && flags.nameref == Some(false) {
                            if self.variables.get(base).is_some_and(|v| v.readonly) {
                                diagnostic!("{command}: {base}: readonly variable");
                                status = 1;
                                continue;
                            }
                            remove_reference = Some(base);
                        }
                        resolved = target;
                        resolved.as_ref()
                    }
                    Err(e) => {
                        diagnostic!("{command}: {name}: {e}");
                        status = 1;
                        continue;
                    }
                }
            } else {
                name
            };
            let target = super::array::subscript(name);
            if flags.nameref == Some(true) && target.is_some() {
                diagnostic!("{command}: {name}: reference variable cannot be an array");
                status = 1;
                continue;
            }
            if attribute && target.is_some() {
                diagnostic!("{command}: {name}: not a valid identifier");
                status = 1;
                continue;
            }
            if target.is_some() && array.is_some() {
                diagnostic!("{command}: {name}: cannot assign list to array member");
                return crate::Flow::Discard(1);
            }
            let name = target.map_or(name, |(base, _)| base);
            if !is_identifier(name) {
                diagnostic!("{command}: {arg}: invalid identifier");
                status = 1;
                continue;
            }
            if name == "PATH" && assigns {
                self.hashes.clear();
            }
            if self.protected_array(name) && array.is_some() {
                continue;
            }
            if self.protected_array(name) && (local || value.is_some()) {
                diagnostic!("{command}: {name}: variable may not be assigned a value");
                status = 1;
                continue;
            }
            let (scope_index, fresh_local) = if name == base {
                (base_scope, creates_local)
            } else {
                scope_for(self, name)
            };
            // Lowercase names have no implicit shell value. Repeated function
            // calls can rule out an inherited binding without scanning environ.
            let fresh_unbound = fresh_local
                && name.as_bytes()[0].is_ascii_lowercase()
                && !self.variables.contains_key(name)
                && {
                    let inherited = self.variables.inherited_variable_names();
                    inherited.last().is_none_or(|last| last.as_ref() < name)
                        || inherited
                            .binary_search_by(|key| key.as_ref().cmp(name))
                            .is_err()
                };
            if fresh_unbound
                && local
                && total_args == operands.len()
                && array.is_none()
                && target.is_none()
                && !append
                && Self::ordinary_assignment(name)
                && bindings.variables.is_empty()
            {
                // A new plain local has no attributes, inherited value or prior binding to restore.
                self.locals[scope_index.unwrap()]
                    .variables
                    .insert(name.to_owned(), None);
                self.bump_env_scope();
                self.store_variable(
                    name,
                    Variable::scalar(value.map(str::to_owned), self.allexport && value.is_some()),
                    false,
                );
                continue;
            }
            if append
                && !fresh_local
                && !fresh_unbound
                && target.is_none()
                && array.is_none()
                && let Some(text) = value
                && !flags.global
                // Let the normal declaration path handle attribute changes,
                // including +n on the reference and +x under allexport.
                && flags.nameref.is_none()
                && !flags.changes_target()
                && Self::ordinary_assignment(name)
                && !name.starts_with("LC_")
                && name != "LANG"
                && bindings.variables.is_empty()
                && {
                    let export = self.allexport;
                    self.variables.value_mut(name, export).is_some_and(|var| {
                        if var.readonly
                            || var.dynamic
                            || var.nameref
                            || var.integer
                            || var.letter_case.is_some()
                            || var.elements.is_some()
                            || var.origin == super::BindingOrigin::CommandPrefix
                            || !var.append_scalar(text, export)
                        {
                            return false;
                        }
                        var.unwritten_redirect_ifs = false;
                        var.mark_declared();
                        true
                    })
                }
            {
                continue;
            }
            let mut var = if fresh_unbound {
                Variable::default()
            } else if fresh_local
                && !flags.inherit
                && !self.shopt.localvar_inherit
                && let Some(outer) = self
                    .variables
                    .get(name)
                    .filter(|v| v.origin != super::BindingOrigin::CommandPrefix)
            {
                // Only these attributes survive shadowing. Keep the outer
                // value in its binding until the declaration is accepted.
                Variable {
                    readonly: outer.readonly,
                    exported: outer.exported,
                    ..Variable::default()
                }
            } else {
                self.declared_variable(name, flags.global)
                    .unwrap_or_default()
            };
            let outer_local = var.readonly
                && fresh_local
                && self.locals[..scope_index.unwrap()]
                    .iter()
                    .any(|scope| scope.variables.contains_key(name));
            let shadow = outer_local && !flags.inherit && !self.shopt.localvar_inherit;
            if var.readonly
                && !shadow
                && (fresh_local && !outer_local
                    || value.is_some()
                    || array.is_some()
                    || flags.integer.is_some()
                    || flags.lower.is_some()
                    || flags.upper.is_some()
                    || flags.capitalize.is_some()
                    || flags.remove_array
                    || flags.remove_associative
                    || flags.array
                    || flags.associative
                    || flags.readonly == Some(false)
                    || flags.nameref.is_some())
            {
                diagnostic!("{command}: {name}: readonly variable");
                if array.is_some() && !fresh_local && !flags.changes_target() {
                    return crate::execute::Flow::Discard(1);
                }
                status = 1;
                continue;
            }
            let new_global = !fresh_local && !var.declared && !self.variables.contains_key(name);
            if var.revive_dynamic {
                let converts =
                    flags.array || flags.associative || target.is_some() || array.is_some();
                if converts && name == "DIRSTACK" && !flags.associative {
                    var.revive_dynamic = false;
                    var.dynamic = true;
                    var.elements = Some(Rc::new(super::array::Elements::Dense(Vec::new())));
                } else if converts {
                    var.revive_dynamic = false;
                    *var.scalar_mut() = self.inherited_value(name);
                } else if value.is_some() {
                    var.revive_dynamic = false;
                    var.dynamic = true;
                }
            }
            var.mark_declared();
            if fresh_local {
                var.dynamic &= flags.inherit || self.shopt.localvar_inherit;
                var.nameref = false;
                if var.origin != super::BindingOrigin::CommandPrefix
                    && !flags.inherit
                    && !self.shopt.localvar_inherit
                {
                    var.readonly = false;
                    var.traced = false;
                    var.integer = false;
                    var.letter_case = None;
                    *var.scalar_mut() = None;
                    var.elements = None;
                    var.array_assigned = false;
                }
            }
            if self.function_depth != 0 && !attribute && !flags.global {
                if var.origin == super::BindingOrigin::CommandPrefix {
                    var.origin = super::BindingOrigin::LocalFromPrefix;
                } else if fresh_local {
                    var.origin = super::BindingOrigin::Ordinary;
                }
            }
            if explicit_ref_element && var.nameref {
                diagnostic!("warning: {name}: removing nameref attribute");
                var.nameref = false;
                *var.scalar_mut() = None;
            }
            let making_array = flags.array || flags.associative || array.is_some();
            if making_array
                && (var.nameref || flags.nameref == Some(true))
                && var.elements.is_none()
            {
                if var.nameref && var.value.is_some() && flags.nameref != Some(true) {
                    diagnostic!("warning: {name}: removing nameref attribute");
                }
                var.nameref = false;
            }
            if let Some(on) = flags
                .nameref
                .filter(|_| !making_array && remove_reference.is_none())
            {
                let dest = value.or(var.value.as_deref()).unwrap_or("");
                if flags.listing_attributes & ListingFilter::bit(b'n') != 0
                    && (target.is_some()
                        || var.elements.is_some()
                        || value.or(var.value.as_deref()).is_some()
                            && !Session::valid_reference_target(dest)
                        || dest == name)
                {
                    if dest.is_empty() && value.is_some() {
                        diagnostic!("{command}: `': not a valid identifier");
                    } else if dest == name {
                        diagnostic!(
                            "{command}: {name}: nameref variable self references not allowed"
                        );
                    } else {
                        diagnostic!(
                            "{command}: `{dest}': invalid variable name for name reference"
                        );
                    }
                    status = 1;
                    continue;
                }
                if on {
                    var.integer = false;
                    var.letter_case = None;
                }
                var.nameref = on;
                self.has_namerefs |= on;
            }
            if flags.nameref == Some(true)
                && making_array
                && (array.is_some() || var.elements.is_some())
            {
                diagnostic!("{command}: {name}: reference variable cannot be an array");
                status = 1;
            }
            if scope_index.is_some()
                && !flags.global
                && !attribute
                && (flags.array || flags.associative)
                && var.elements.is_none()
                && var.value.is_some()
                && !flags.inherit
                && !self.shopt.localvar_inherit
            {
                *var.scalar_mut() = None;
                var.array_assigned = true;
            }
            let new_subscript = target.is_some() && var.elements.is_none();
            if let Err(e) = flags.apply_value_attributes(&mut var, target.is_some(), assigns) {
                diagnostic!("{command}: {name}: {e}");
                status = 1;
                continue;
            }
            if fresh_local {
                if var.inherited_bytes {
                    self.inherited_bytes_locals
                        .get_or_insert_with(Default::default)
                        .entry(name.into())
                        .or_insert(scope_index.unwrap());
                }
                let (previous, from_prefix) = match bindings.variables.remove(name) {
                    Some(original) => (original, true),
                    None => (self.variables.remove(name), false),
                };
                let scope = &mut self.locals[scope_index.unwrap()];
                if name == "BASH_XTRACEFD" {
                    scope.trace_fd = if from_prefix {
                        bindings.trace_fd.take()
                    } else {
                        self.trace_fd
                    };
                }
                if name == "IFS" {
                    scope.prefix_ifs = bindings
                        .prefix_ifs
                        .take()
                        .or_else(|| self.prefix_ifs.take());
                }
                if name == "OPTIND" {
                    scope.opt_offset = Some(self.opt_offset);
                    self.opt_offset = 0;
                }
                scope.note_locale_variable(name);
                scope.variables.insert(name.into(), previous);
                self.bump_env_scope();
                // Arithmetic and subscript expressions see the new local even
                // while its initializer is still being evaluated.
                if var.integer || target.is_some() || array.is_some() {
                    self.store_variable(name, var.clone(), false);
                }
            }
            let mut initializer_error = array.and_then(|(_, items, _)| items.initializer_error());
            if let Some(text) = value
                && (target.is_none() || flags.array || flags.associative)
                && array.is_none()
                && var.elements.is_some()
                && (!attribute || flags.array || flags.associative)
                && text.starts_with('(')
                && text.ends_with(')')
            {
                let parts = match crate::parser::quoted_initializer(text) {
                    Ok(parts) => parts,
                    Err(e) => {
                        diagnostic!("{command}: {name}: {}", e.message());
                        return crate::Flow::Discard(1);
                    }
                };
                let captured = std::cell::Cell::new(None);
                let items = crate::expansion::Expansion::new(self, previous_status, &captured)
                    .array_items(parts, var.associative().is_some(), false);
                match items.and_then(|items| {
                    initializer_error = items.initializer_error();
                    Ok(self.array_items(name, flags.global, &mut var, append, &items)?)
                }) {
                    Ok(()) => {}
                    Err(e) => {
                        self.store_declaration(name, var, flags.global);
                        e.report(&format!("{command}: {name}: "));
                        return e.flow(self);
                    }
                }
            } else if let Some(text) = value
                && let Err(e) = assign_value(
                    self,
                    &mut var,
                    name,
                    target.map(|(_, expr)| expr),
                    text,
                    append,
                    flags.global,
                )
            {
                let flow = e.flow(self);
                if !matches!(flow, crate::Flow::Continue(_)) {
                    e.report(&format!("{command}: "));
                    return flow;
                }
                if var.integer
                    && var.nameref
                    && flags.integer == Some(true)
                    && flags.nameref == Some(true)
                {
                    if fresh_local {
                        var.nameref = false;
                        self.store_declaration(name, var, false);
                    }
                } else {
                    diagnostic!("{command}: {e}");
                    if target.is_some() && var.elements.is_some() {
                        var.array_assigned |= new_subscript;
                        self.store_declaration(name, var, flags.global);
                    }
                }
                status = 1;
                continue;
            }
            if self.allexport
                && (value.is_some()
                    || new_global && array.is_none() && !flags.array && !flags.associative)
            {
                var.exported = true;
            } else if let Some(on) = flags.exported {
                var.exported = on;
            }
            if let Some((append, items, _)) = array
                && let Err(e) = self.array_items(name, flags.global, &mut var, append, items)
            {
                self.store_declaration(name, var, flags.global);
                diagnostic!("{command}: {name}: {e}");
                return crate::Flow::Discard(1);
            }
            if let Some(on) = flags.readonly {
                var.readonly = on;
            }
            let visible = !flags.global
                || !self
                    .locals
                    .iter()
                    .any(|scope| scope.variables.contains_key(name));
            if visible
                && value.is_some()
                && name == "HISTFILESIZE"
                && let Some(value) = var.value.as_deref()
            {
                self.apply_history_limit(name, value);
            }
            if assigns {
                self.store_declaration(name, var, flags.global);
            } else {
                // Bare readonly/export only change attributes. A bare declare
                // also applies the special parameter's assignment behavior.
                self.store_variable(name, var, flags.global);
            }
            if (flags.readonly == Some(true) || flags.exported == Some(true))
                && (attribute
                    || scope_index.is_none()
                    || bindings
                        .variables
                        .get(name)
                        .is_some_and(|saved| saved.as_ref().is_some_and(|caller| caller.readonly)))
            {
                match self.promote_prefix_attribute(name, bindings, !attribute) {
                    Ok(false) if value.is_some() => status = 1,
                    Ok(_) => {}
                    Err(error) => {
                        error.report(&format!("{command}: "));
                        return error.flow(self);
                    }
                }
            } else if !attribute && !flags.global && scope_index.is_some() {
                bindings.variables.remove(name);
            }
            if let Some(source) = remove_reference
                && let Some(reference) = self.variables.get_mut(source)
            {
                reference.nameref = false;
            }
            if let Some(error) = initializer_error {
                let error = crate::expansion::Error::discard(error);
                error.report(&format!("{command}: {name}: "));
                return error.flow(self);
            }
        }
        crate::execute::Flow::Continue(status)
    }

    // Promoting a temporary scalar binds its value to element zero of the
    // caller's array. A temporary that is itself an array supplies the whole value.
    pub(super) fn promote_prefix_attribute(
        &mut self,
        name: &str,
        bindings: &mut super::Bindings,
        declaration: bool,
    ) -> Result<bool, crate::expansion::Error> {
        let Some(Some(mut outer)) = bindings.variables.remove(name) else {
            return Ok(true);
        };
        if outer.readonly {
            // A later prefix substitution may have made the caller readonly.
            // Its attributes can be promoted, but its value is protected.
            diagnostic!("{name}: readonly variable");
            outer.exported |= self.variables.get(name).is_some_and(|var| var.exported);
            self.store_variable(name, outer, false);
            return Ok(false);
        }
        if outer.elements.is_none() {
            return Ok(true);
        }
        let Some(prefix) = self
            .variables
            .get(name)
            .filter(|v| {
                v.origin == super::BindingOrigin::CommandPrefix
                    && v.elements.is_none()
                    && !v.nameref
            })
            .cloned()
        else {
            return Ok(true);
        };
        let mut promoted = outer.clone();
        let integer = outer.integer || prefix.integer;
        let raw = prefix.value.as_deref().unwrap_or("");
        let converted;
        let value = if integer {
            if declaration {
                // declare evaluates against the caller's array. export/readonly
                // still see the temporary scalar until promotion is complete.
                self.variables.insert(name.into(), outer.clone());
            } else if let Some(temp) = self.variables.get_mut(name) {
                temp.readonly = false;
            }
            converted = match self.integer_value(None, raw, false) {
                Ok(number) => number,
                Err(error) => {
                    self.store_variable(name, outer, false);
                    return Err(crate::expansion::Error::discard(error).in_expression(raw));
                }
            };
            let active = self.variables.get(name).and_then(|v| v.elements.as_ref());
            if declaration {
                promoted.elements = active.cloned();
            } else if let Some(writes) = active {
                // Arithmetic can turn the temporary scalar into an indexed
                // array. Keep its sibling writes alongside untouched caller keys.
                let elements = promoted.make_array();
                for (index, value) in writes.iter() {
                    if index != 0 {
                        elements.insert(index, value.to_owned());
                    }
                }
            }
            converted.as_str()
        } else {
            // Only arithmetic can mutate sibling elements before the store.
            // Give the plain store ownership of the caller's array.
            outer.elements = None;
            raw
        };
        // The integer operand has already run; the final store still applies
        // case conversion and the normal element-zero behavior of live arrays.
        promoted.integer = false;
        promoted.letter_case = outer.letter_case.max(prefix.letter_case);
        if let Err(error) = assign_value(self, &mut promoted, name, None, value, false, false) {
            if !integer {
                outer.elements = promoted.elements;
            }
            self.store_variable(name, outer, false);
            return Err(error);
        }
        promoted.exported |= prefix.exported;
        promoted.readonly |= prefix.readonly;
        promoted.integer = integer;
        promoted.traced |= prefix.traced;
        self.store_declaration(name, promoted, false);
        Ok(true)
    }

    // A failed initializer can still commit a partially populated declaration.
    fn store_declaration(&mut self, name: &str, var: Variable, global: bool) {
        if self.store_variable(name, var, global) {
            if name == "HISTSIZE" {
                self.refresh_history_size();
            } else {
                self.refresh_binding_setting(name);
            }
        }
    }

    // Return whether this write replaced the visible binding.
    pub(super) fn store_variable(&mut self, name: &str, mut var: Variable, global: bool) -> bool {
        // The directory stack is a live indexed array. Index zero is the
        // current directory; assignments only replace existing stack slots.
        if name == "DIRSTACK"
            && var.dynamic
            && let Some(values) = var.elements.take()
        {
            for (index, slot) in self.dir_stack.iter_mut().rev().enumerate() {
                if let Some(value) = values.get(&(index as i64 + 1)) {
                    super::copy_text(slot, value);
                }
            }
        }
        if global
            && let Some(saved) = self
                .locals
                .iter_mut()
                .find_map(|scope| scope.variables.get_mut(name))
        {
            *saved = Some(var);
            self.bump_env_scope();
            false
        } else {
            self.variables.insert(name.into(), var);
            true
        }
    }

    pub(super) fn scoped_variable(&self, name: &str, global: bool) -> Option<&Variable> {
        if global {
            self.locals
                .iter()
                .find_map(|scope| scope.variables.get(name))
                .map(Option::as_ref)
                .unwrap_or_else(|| self.variables.get(name))
        } else {
            self.variables.get(name)
        }
    }

    pub(super) fn declared_variable(&self, name: &str, global: bool) -> Option<Variable> {
        self.declaration(name, global, None).map(Cow::into_owned)
    }

    fn declaration(
        &self,
        name: &str,
        global: bool,
        listing: Option<ListingFilter>,
    ) -> Option<Cow<'_, Variable>> {
        let entry = self.scoped_variable(name, global);
        if name == "PIPESTATUS" && entry.is_none() && self.pipe_status.first.is_none() {
            return None;
        }
        if listing.is_none()
            && let Some(var) = entry
            && !var.dynamic
            && !matches!(name, "BASHOPTS" | "SHELLOPTS")
        {
            return Some(Cow::Borrowed(var));
        }
        let live_table =
            matches!(name, "BASH_ALIASES" | "BASH_CMDS") && entry.is_none_or(|v| v.dynamic);
        let live_dirs = name == "DIRSTACK" && entry.is_none_or(|v| v.dynamic);
        let array = live_dirs
            || entry.map_or_else(
                || Self::builtin_array_parameter(name),
                |v| v.elements.is_some(),
            );
        let assoc = live_table || entry.and_then(Variable::associative).is_some();
        let mut var = match entry {
            Some(var) => Cow::Borrowed(var),
            None => Cow::Owned(Variable {
                declared: true,
                readonly: Self::builtin_readonly(name),
                dynamic: super::dynamic::is_dynamic(name)
                    || Self::listed_dynamic_text(name)
                    || self.protected_array(name)
                    || live_table
                    || live_dirs,
                integer: super::dynamic::integer_attribute(name)
                    || matches!(name, "PPID" | "EUID" | "UID" | "BASHPID" | "HISTCMD"),
                ..Variable::default()
            }),
        };
        // Bash adds the integer attribute on the first read of SECONDS.
        if name == "SECONDS" && var.dynamic && listing.is_some() && !self.dynamic.seconds_read.get()
        {
            var.to_mut().integer = false;
        }
        if entry.is_none() && !array {
            var.to_mut().exported = matches!(name, "PWD" | "OLDPWD")
                || if listing.is_some() {
                    self.listed_environment()
                        .contains_key(std::ffi::OsStr::new(name))
                } else {
                    std::env::var_os(name).is_some()
                };
        }
        if listing.is_some_and(|filter| !filter.matches(&var, array, assoc)) {
            return None;
        }
        if live_table {
            let var = var.to_mut();
            var.mark_declared();
            var.dynamic = true;
            var.array_assigned = true;
            var.elements = Some(Rc::new(super::array::Elements::Associative(
                self.table_snapshot(name),
            )));
        } else if array && (entry.is_none() || var.dynamic) {
            let values = if listing.is_some() && self.empty_array_listing(name) {
                Vec::new()
            } else {
                self.array_values(name)
            };
            let var = var.to_mut();
            var.array_assigned = name != "FUNCNAME" || self.in_function();
            var.elements = Some(Rc::new(super::array::Elements::Dense(values)));
        } else if entry.is_none() || var.dynamic || matches!(name, "SHELLOPTS" | "BASHOPTS") {
            let value = if listing.is_some() {
                self.listed_scalar(name, entry).map(Cow::into_owned)
            } else {
                self.inherited_value(name)
            };
            if entry.is_none() && value.is_none() {
                if var.exported && Self::inherited_non_utf8(name) {
                    var.to_mut().inherited_bytes = true;
                    return Some(var);
                }
                if name != "OLDPWD"
                    && !(listing.is_some() && (var.dynamic || Self::listed_dynamic_text(name)))
                {
                    return None;
                }
            }
            *var.to_mut().scalar_mut() = value;
        }
        Some(var)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_declaration_bypasses_all_active_function_locals() {
        let mut s = Session::default();
        s.assign("x", "a");
        for inner in ["b", "c"] {
            s.enter_function(&mut Default::default());
            assert_eq!(
                s.declare(
                    "local",
                    &[format!("x={inner}")],
                    None,
                    0,
                    &mut Default::default()
                ),
                crate::Flow::Continue(0)
            );
        }
        assert_eq!(
            s.declare(
                "declare",
                &["-g".into(), "x+=d".into()],
                None,
                0,
                &mut Default::default()
            ),
            crate::Flow::Continue(0)
        );
        assert_eq!(s.get("x").as_deref(), Some("c"));
        s.leave_function();
        assert_eq!(s.get("x").as_deref(), Some("b"));
        s.leave_function();
        assert_eq!(s.get("x").as_deref(), Some("ad"));
    }
}
