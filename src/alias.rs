use std::collections::BTreeMap;
use std::io::Write;
use std::rc::Rc;

use crate::Session;

#[derive(Clone, Debug, Default)]
pub struct Aliases(pub(crate) Option<Rc<Table>>);

#[derive(Clone, Debug, Default)]
pub(crate) struct Table {
    entries: BTreeMap<String, String>,
    multiline: usize,
}

impl Drop for Table {
    fn drop(&mut self) {
        crate::parser::forget_merged_aliases(self);
    }
}

impl std::ops::Deref for Table {
    type Target = BTreeMap<String, String>;

    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

impl Table {
    pub(crate) fn insert(&mut self, name: String, value: String) {
        self.multiline += usize::from(value.contains('\n'));
        if let Some(old) = self.entries.insert(name, value) {
            self.multiline -= usize::from(old.contains('\n'));
        }
    }

    pub(crate) fn remove(&mut self, name: &str) -> bool {
        let Some(old) = self.entries.remove(name) else {
            return false;
        };
        self.multiline -= usize::from(old.contains('\n'));
        true
    }

    pub(crate) fn has_multiline(&self) -> bool {
        self.multiline != 0
    }
}

impl Session {
    pub(crate) fn reads_aliases(&self) -> bool {
        self.shopt.expand_aliases && self.aliases.0.is_some()
    }
}

impl Aliases {
    pub(crate) fn insert(&mut self, name: &str, value: &str) -> Result<(), &'static str> {
        if name.is_empty()
            || name
                .chars()
                .any(|c| matches!(c, ' ' | '\t' | '\n') || "/$`=;&|()<>'\"\\".contains(c))
        {
            return Err("invalid alias name");
        }
        crate::parser::clear_alias_masks();
        Rc::make_mut(self.0.get_or_insert_with(Rc::default)).insert(name.into(), value.into());
        Ok(())
    }

    pub(crate) fn may_occur(&self, text: &str) -> bool {
        let Some(table) = &self.0 else { return false };
        if table.len() <= 3 {
            return table.keys().any(|name| text.contains(name));
        }
        // A larger table is cheaper to probe at literal word boundaries.
        // Continued words can combine physical lines into a single alias.
        text.contains("\\\n")
            || text
                .split(|c| {
                    matches!(
                        c,
                        ' ' | '\t'
                            | '\n'
                            | ';'
                            | '|'
                            | '&'
                            | '<'
                            | '>'
                            | '('
                            | ')'
                            | '\\'
                            | '\''
                            | '"'
                            | '`'
                            | '$'
                    )
                })
                .any(|word| !word.is_empty() && table.contains_key(word))
    }

    pub(crate) fn first_with_prefix(&self, prefix: &str) -> Option<&str> {
        use std::ops::Bound::{Included, Unbounded};
        let (name, _) = self
            .0
            .as_ref()?
            .range::<str, _>((Included(prefix), Unbounded))
            .next()?;
        name.starts_with(prefix).then_some(name)
    }

    pub fn names(&self) -> impl Iterator<Item = &String> {
        self.0.iter().flat_map(|map| map.keys())
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.as_ref()?.get(name).map(String::as_str)
    }
}

pub fn declaration(name: &str, value: &str) -> String {
    let mut text = format!("{}{name}=", prefix(name, true));
    crate::word::quote::push_single_quote(&mut text, value);
    text
}

fn prefix(name: &str, command: bool) -> &'static str {
    if !command {
        ""
    } else if name.starts_with('-') {
        "alias -- "
    } else {
        "alias "
    }
}

pub fn builtin(cmd: &str, mut args: &[String], session: &mut Session) -> u8 {
    let remove = cmd == "unalias";
    let mut print_all = false;
    let mut clear = false;
    let usage = || {
        let syntax = if remove {
            "unalias [-a] name [name ...]"
        } else {
            "alias [-p] [name[=value] ... ]"
        };
        let _ = writeln!(std::io::stderr().lock(), "{cmd}: usage: {syntax}");
        2
    };
    while let Some(arg) = crate::builtins::flags::next(&mut args) {
        for flag in arg[1..].chars() {
            match (remove, flag) {
                (false, 'p') => print_all = true,
                (true, 'a') => clear = true,
                _ => {
                    diagnostic!("{cmd}: -{flag}: invalid option");
                    return usage();
                }
            }
        }
    }
    if clear {
        crate::parser::clear_alias_masks();
        session.aliases.0 = None;
        return 0;
    }
    if remove && args.is_empty() {
        return usage();
    }
    let mut out = crate::builtins::StdoutFd(Some(cmd));
    let command_prefix = !session.posix || print_all;
    let mut buffer = String::new();
    let record = |out: &mut crate::builtins::StdoutFd,
                  buffer: &mut String,
                  name: &str,
                  value: &str|
     -> std::io::Result<()> {
        buffer.push_str(prefix(name, command_prefix));
        buffer.push_str(name);
        buffer.push('=');
        crate::word::quote::push_single_quote(buffer, value);
        buffer.push('\n');
        if buffer.len() >= 16 * 1024 {
            out.write_all(buffer.as_bytes())?;
            buffer.clear();
        }
        Ok(())
    };
    if !remove
        && (print_all || args.is_empty())
        && let Some(map) = &session.aliases.0
    {
        for (name, value) in map.iter() {
            if record(&mut out, &mut buffer, name, value).is_err() {
                return 1;
            }
        }
    }
    if print_all && session.shopt.compat > 52 {
        args = &[];
    }
    let mut status = 0;
    for arg in args {
        if !remove
            && let Some((name, value)) = arg.split_once('=')
            && !name.is_empty()
        {
            if let Err(e) = session.aliases.insert(name, value) {
                diagnostic!("alias: {name}: {e}");
                status = 1;
            }
            continue;
        }
        if remove
            && session
                .aliases
                .0
                .as_mut()
                .is_some_and(|map| Rc::make_mut(map).remove(arg))
        {
            crate::parser::clear_alias_masks();
            if session.aliases.0.as_ref().is_some_and(|map| map.is_empty()) {
                session.aliases.0 = None;
            }
            continue;
        }
        if let Some(value) = session.aliases.get(arg) {
            if record(&mut out, &mut buffer, arg, value).is_err() {
                return 1;
            }
        } else {
            if out.write_all(buffer.as_bytes()).is_err() {
                return 1;
            }
            buffer.clear();
            diagnostic!("{cmd}: {arg}: not found");
            status = 1;
        }
    }
    if out
        .write_all(buffer.as_bytes())
        .and_then(|_| out.flush())
        .is_err()
    {
        1
    } else {
        status
    }
}
