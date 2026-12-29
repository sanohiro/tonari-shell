mod export_unset;
mod format;
use format::*;
pub(crate) mod array;
mod assoc;
mod declare;
mod directories;
pub(crate) use directories::same_directory;
mod dynamic;
mod functions;
mod getopts;
pub(crate) mod mapfile;
mod options;
mod positional;
pub(crate) use positional::Positional;
pub(crate) mod printf;
mod read;
pub(crate) use read::LineSizes;

pub(crate) const CHILD_ENVIRONMENT_CACHE_BYTES: usize = 256 * 1024;

// Keep ordinary reusable buffers hot and return a one-off large allocation
// once the next value is much smaller.
pub(crate) fn copy_text(slot: &mut String, value: &str) {
    if slot.capacity() > 64 * 1024 && value.len() < slot.capacity() / 4 {
        *slot = value.to_owned();
    } else {
        value.clone_into(slot);
    }
}

pub(crate) fn trim_vec<T>(values: &mut Vec<T>) {
    if values.capacity() > 64 * 1024 / size_of::<T>().max(1) && values.len() < values.capacity() / 4
    {
        values.shrink_to_fit();
    }
}

fn trim_name_table<K: Eq + std::hash::Hash, V>(table: &mut HashMap<K, V>) {
    if table.capacity() >= 512 && table.len() < table.capacity() / 4 {
        table.shrink_to_fit();
    }
}

macro_rules! bash_version {
    ($major:literal, $minor:literal, $patch:literal, $build:literal, $vendor:literal) => {
        pub(crate) const BASH_SERIES: &str = concat!($major, ".", $minor);
        pub(crate) const BASH_RELEASE: &str = concat!($major, ".", $minor, ".", $patch);
        const BASH_VERSION: &str =
            concat!($major, ".", $minor, ".", $patch, "(", $build, ")-", $vendor);
        const BASH_VERSINFO: [&str; 5] = [$major, $minor, $patch, $build, $vendor];
    };
}
bash_version!("5", "2", "0", "1", "tonari");

const NAMEREF_LIMIT: usize = 32;

pub(crate) const READONLY: &str = "readonly variable";
pub(crate) const SUBSCRIPT_RANGE: &str = "array subscript out of range";

use foldhash::HashMap;
use std::borrow::Cow;
use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use crate::parser::{FunctionDefinition, is_identifier};

const CHARACTER_LOCALE_NAMES: [&str; 3] = ["LC_ALL", "LC_CTYPE", "LANG"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CharacterLocale {
    Ascii,
    Utf8,
    Turkic,
}

impl CharacterLocale {
    pub(crate) fn from_name(name: &str) -> Self {
        match name {
            "" | "C" | "POSIX" => Self::Ascii,
            _ if matches!(name.split(['_', '.', '@', '-']).next(), Some("tr" | "az")) => {
                Self::Turkic
            }
            _ => Self::Utf8,
        }
    }
}

// When a prefix promotion combines case attributes, Bash gives capitalize
// priority over uppercase, then lowercase.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum LetterCase {
    Lower,
    Upper,
    Capitalize,
}

impl LetterCase {
    // Upper/lowercasing ASCII may need the Turkic mapping for i/I.
    fn ascii_without_locale(self, bytes: &[u8]) -> bool {
        match self {
            Self::Upper => !bytes.contains(&b'i'),
            Self::Lower => !bytes.contains(&b'I'),
            Self::Capitalize => false,
        }
    }

    fn convert(self, mut text: String, locale: impl FnOnce() -> CharacterLocale) -> String {
        if self == LetterCase::Capitalize {
            return crate::pattern::capitalize(text, locale());
        }
        let upper = self == LetterCase::Upper;
        if text.is_ascii() && self.ascii_without_locale(text.as_bytes()) {
            if upper {
                text.make_ascii_uppercase();
            } else {
                text.make_ascii_lowercase();
            }
            text
        } else {
            crate::pattern::case_chars(text, upper, true, None, locale())
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum BindingOrigin {
    #[default]
    Ordinary,
    CommandPrefix,
    ExpandingPrefix,
    LocalFromPrefix,
}

// These shell options follow the visible binding on assignment, shadowing,
// restoration and unset. Other special parameters perform one-time actions.
#[derive(Clone, Copy)]
enum BindingSetting {
    GlobIgnore,
    ExecIgnore,
    IgnoreEof,
    Posix,
    Compatibility,
    TraceFd,
}

#[derive(Clone)]
struct ReferencedGlobIgnore {
    value: Option<String>,
}

impl BindingSetting {
    fn named(name: &str) -> Option<Self> {
        match name {
            "EXECIGNORE" => Some(Self::ExecIgnore),
            "GLOBIGNORE" => Some(Self::GlobIgnore),
            "IGNOREEOF" | "ignoreeof" => Some(Self::IgnoreEof),
            "POSIXLY_CORRECT" => Some(Self::Posix),
            "BASH_COMPAT" => Some(Self::Compatibility),
            "BASH_XTRACEFD" => Some(Self::TraceFd),
            _ => None,
        }
    }

    fn refresh(self, session: &mut Session, name: &str) {
        if let Self::ExecIgnore = self {
            crate::execute::IgnoredExecutables::retain(session.stored_scalar(name));
            return;
        }
        if let Self::GlobIgnore = self
            && let Some(var) = session.variables.get(name)
            && !var.nameref
        {
            let value = var
                .elements
                .as_deref()
                .map_or(var.value.as_deref(), |a| a.get(&0));
            session.shopt.glob.set_ignore(value);
            session.referenced_globignore = None;
            return;
        }
        let target = session.reference_name(name).ok();
        let array = target
            .as_deref()
            .and_then(|s| session.variables.get(s))
            .is_some_and(|v| v.elements.is_some());
        let value = session.get(name);
        self.apply(session, value.as_deref(), array);
        if let Self::GlobIgnore = self
            && session.is_nameref(name)
        {
            session.referenced_globignore = Some(Box::new(ReferencedGlobIgnore { value }));
        }
    }

    fn apply(self, session: &mut Session, value: Option<&str>, array: bool) {
        let value = match (self, array) {
            // An array binding is present even when index zero is absent.
            // Only a scalar selects a numeric compatibility level or EOF limit.
            (Self::Posix | Self::IgnoreEof, true) => Some(""),
            (Self::Compatibility, true) => None,
            _ => value,
        };
        match self {
            Self::GlobIgnore => {
                session.shopt.glob.set_ignore(value);
                session.referenced_globignore = None;
            }
            Self::ExecIgnore => crate::execute::IgnoredExecutables::retain(value),
            Self::IgnoreEof => session.set_eof_variable(value),
            Self::Posix => session.apply_posix_mode(value.is_some()),
            Self::Compatibility => session.apply_compat(value.unwrap_or("")),
            Self::TraceFd => session.set_trace_fd(value.unwrap_or(""), None),
        }
    }
}

#[derive(Clone, Default)]
struct Variable {
    // A binding keeps its name in saved scopes. The process environment is
    // immutable until exec or entry into a new shell session.
    inherited: std::cell::OnceCell<bool>,
    // The scalar is still the process's non-UTF-8 value. Attribute changes
    // must preserve those bytes without importing them into script text.
    inherited_bytes: bool,
    dynamic: bool,
    // Bash keeps an inherited assignment callback on an unset local.
    revive_dynamic: bool,
    origin: BindingOrigin,
    letter_case: Option<LetterCase>,
    nameref: bool,
    readonly: bool,
    traced: bool,
    integer: bool,
    array_assigned: bool,
    elements: Option<Rc<array::Elements>>,
    declared: bool,
    // A new prefix name enters parameter-name expansion inside a called function.
    name_depth: u32,
    substitution_path_binding: bool,
    unwritten_redirect_ifs: bool,
    value: Option<String>,
    char_count: std::cell::Cell<u32>,
    exported: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NameList {
    Declared,
    Assigned,
    Exported,
    Parameter(u32),
}

impl Variable {
    fn visible_in(&self, list: NameList) -> bool {
        self.declared
            && (list != NameList::Exported || self.exported)
            && !matches!(list, NameList::Parameter(depth) if self.name_depth > depth)
            && (list == NameList::Declared
                || self.value.is_some()
                || self.inherited_bytes
                || self.array_assigned
                || self.dynamic)
    }

    fn mark_declared(&mut self) {
        self.declared = true;
        self.name_depth = 0;
        self.substitution_path_binding = false;
    }

    fn mark_assigned(&mut self) {
        self.mark_declared();
        self.unwritten_redirect_ifs = false;
    }

    fn exports_inherited_bytes(&self) -> bool {
        self.inherited_bytes && self.exported && self.value.is_none() && self.elements.is_none()
    }

    fn scalar_mut(&mut self) -> &mut Option<String> {
        self.inherited_bytes = false;
        self.char_count.set(0);
        &mut self.value
    }

    // Probing an in-place update must leave an inherited byte value intact
    // if the full assignment path still has to evaluate the RHS.
    fn existing_scalar_mut(&mut self) -> Option<&mut String> {
        let value = self.value.as_mut()?;
        self.char_count.set(0);
        Some(value)
    }

    fn append_scalar(&mut self, suffix: &str, allexport: bool) -> bool {
        let Some(value) = self.value.as_mut() else {
            return false;
        };
        value.push_str(suffix);
        let cached = self.char_count.get();
        if cached != 0 {
            let length = u32::try_from(crate::word::character_count(suffix))
                .ok()
                .and_then(|length| cached.checked_add(length));
            self.char_count.set(length.unwrap_or(0));
        }
        self.mark_assigned();
        self.exported |= allexport;
        true
    }

    fn assign_existing(&mut self, value: Cow<'_, str>, append: bool, allexport: bool) -> bool {
        if self.dynamic || self.letter_case.is_some() || self.readonly || self.elements.is_some() {
            return false;
        }
        let integer = self.integer;
        if append && !integer {
            return self.append_scalar(&value, allexport);
        }
        let Some(current) = self.existing_scalar_mut() else {
            return false;
        };
        if integer {
            let Some(rhs) = Session::plain_decimal(&value) else {
                return false;
            };
            let result = if append {
                let Some(lhs) = Session::plain_decimal(current) else {
                    return false;
                };
                lhs.wrapping_add(rhs)
            } else {
                rhs
            };
            copy_text(current, itoa::Buffer::new().format(result));
        } else {
            match value {
                Cow::Borrowed(s) => copy_text(current, s),
                Cow::Owned(s) => *current = s,
            }
        }
        self.exported |= allexport;
        self.mark_assigned();
        true
    }

    fn inherited(&self, name: &str) -> bool {
        *self
            .inherited
            .get_or_init(|| std::env::var_os(name).is_some())
    }

    fn scalar(value: Option<String>, exported: bool) -> Self {
        Self {
            declared: true,
            value,
            exported,
            ..Self::default()
        }
    }
}

static NEXT_COLLATE_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_collate_generation() -> u64 {
    NEXT_COLLATE_GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn is_collate_variable(name: &str) -> bool {
    matches!(name, "LC_ALL" | "LC_COLLATE" | "LANG")
}

// Sorted names from the process environment and the shell's own variables.
// Most new bindings, such as function locals, match no environment name.
// The filter rejects them without searching the list.
struct InheritedNames {
    names: Vec<Cow<'static, str>>,
    environment: [u64; 4],
}

impl InheritedNames {
    fn bit(name: &str) -> (usize, u64) {
        let bytes = name.as_bytes();
        let first = bytes.first().copied().unwrap_or(0) as usize;
        let last = bytes.last().copied().unwrap_or(0) as usize;
        let hash = (bytes.len() * 31 + first * 7 + last) & 255;
        (hash / 64, 1 << (hash % 64))
    }

    fn in_environment(&self, name: &str) -> bool {
        let (word, bit) = Self::bit(name);
        self.environment[word] & bit != 0
            && self
                .names
                .binary_search_by(|key| key.as_ref().cmp(name))
                .is_ok_and(|i| matches!(self.names[i], Cow::Owned(_)))
    }
}

// Any unrestricted mutation may change which bindings reach a child. Ordinary
// scalar assignments only change membership when allexport is enabled.
#[derive(Clone)]
struct Variables {
    inherited_names: std::cell::OnceCell<Rc<InheritedNames>>,
    // A binding name is immutable, including while it is indexed for lookup.
    entries: HashMap<Box<str>, Variable>,
    environment_names: std::cell::OnceCell<Option<EnvironmentNames>>,
    prefix_names: std::cell::RefCell<Option<VariablePrefix>>,
    long_miss: std::cell::RefCell<Option<NoLongerMatch>>,
    env_generation: u64,
    collate_generation: u64,
}

impl Default for Variables {
    fn default() -> Self {
        Self {
            inherited_names: std::cell::OnceCell::new(),
            entries: HashMap::default(),
            environment_names: std::cell::OnceCell::new(),
            prefix_names: std::cell::RefCell::new(None),
            long_miss: std::cell::RefCell::new(None),
            env_generation: 0,
            collate_generation: next_collate_generation(),
        }
    }
}

// Short-lived exported prefixes usually add just one name between child
// launches. Keep those changes separate from the potentially large shared list.
#[derive(Clone)]
struct EnvironmentNames {
    stable: Rc<[Box<str>]>,
    prefixes: Vec<Box<str>>,
    added: Vec<Box<str>>,
    bytes: usize,
}

#[derive(Clone)]
struct VariablePrefix {
    text: String,
    keys: Vec<Box<str>>,
    scope: PrefixScope,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PrefixScope {
    All,
    Exported,
    Both,
}

impl VariablePrefix {
    const SHARED_BYTES: usize = 32 * 1024;

    fn invalidate_on_export(cache: &mut Option<Self>, name: &str) {
        if cache
            .as_ref()
            .is_some_and(|old| old.scope == PrefixScope::Exported && name.starts_with(&old.text))
        {
            *cache = None;
        }
    }
}

// Every name is either at most min_len bytes long or differs at a recorded
// byte. At min_len an exact hash lookup can still match. Longer queries
// have no matches. The proof stays valid until a key changes.
#[derive(Default, Clone)]
struct NoLongerMatch {
    min_len: usize,
    bytes: Vec<(usize, u8)>,
}

impl NoLongerMatch {
    fn covers(&self, query: &[u8]) -> bool {
        query.len() >= self.min_len && self.bytes.iter().all(|&(i, b)| query.get(i) == Some(&b))
    }
}

impl std::ops::Deref for Variables {
    type Target = HashMap<Box<str>, Variable>;
    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

impl std::ops::DerefMut for Variables {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.invalidate_names();
        &mut self.entries
    }
}

impl Variables {
    fn invalidate_names(&mut self) {
        self.environment_names.take();
        self.prefix_names.get_mut().take();
        self.long_miss.get_mut().take();
        self.env_generation = self.env_generation.wrapping_add(1);
        self.collate_generation = next_collate_generation();
    }

    fn inherited_variable_names(&self) -> &[Cow<'static, str>] {
        Self::inherited_names_in(&self.inherited_names)
    }

    fn inherited_names_in(cache: &std::cell::OnceCell<Rc<InheritedNames>>) -> &[Cow<'static, str>] {
        &Self::inherited_in(cache).names
    }

    fn inherited_in(cache: &std::cell::OnceCell<Rc<InheritedNames>>) -> &InheritedNames {
        // Only a fresh shell session changes the inherited process environment.
        // Shell bindings, tombstones and optional names remain live overlays.
        cache.get_or_init(|| {
            let mut names: Vec<_> = std::env::vars_os()
                .filter_map(|(key, _)| key.into_string().ok())
                .filter(|key| is_identifier(key))
                .map(Cow::Owned)
                .collect();
            names.extend(
                [
                    "PWD",
                    "OLDPWD",
                    "SHELL",
                    "TERM",
                    "_",
                    "IFS",
                    "PATH",
                    "OPTIND",
                    "OPTERR",
                    "UID",
                    "EUID",
                    "PPID",
                    "BASHOPTS",
                    "SHELLOPTS",
                    "BASH",
                    "BASH_VERSION",
                    "BASHPID",
                    "BASH_ARGV0",
                    "BASH_COMMAND",
                    "BASH_SUBSHELL",
                    "LINENO",
                    "EPOCHSECONDS",
                    "EPOCHREALTIME",
                    "BASH_VERSINFO",
                    "BASH_ALIASES",
                    "BASH_CMDS",
                    "SECONDS",
                    "RANDOM",
                    "SRANDOM",
                    "BASH_MONOSECONDS",
                    "BASH_ARGC",
                    "BASH_ARGV",
                    "BASH_SOURCE",
                    "BASH_LINENO",
                    "FUNCNAME",
                    "DIRSTACK",
                    "PIPESTATUS",
                    "HISTCMD",
                    "GROUPS",
                    "HOSTTYPE",
                    "HOSTNAME",
                    "PS4",
                    "OSTYPE",
                    "MACHTYPE",
                ]
                .into_iter()
                .map(Cow::Borrowed),
            );
            // If a synthesized name also came from environ, keep the owned
            // process entry when removing duplicates.
            names.sort_unstable_by(|a, b| {
                a.cmp(b)
                    .then_with(|| matches!(a, Cow::Borrowed(_)).cmp(&matches!(b, Cow::Borrowed(_))))
            });
            names.dedup();
            let mut environment = [0; 4];
            for name in names.iter().filter(|name| matches!(name, Cow::Owned(_))) {
                let (word, bit) = InheritedNames::bit(name);
                environment[word] |= bit;
            }
            Rc::new(InheritedNames { names, environment })
        })
    }

    fn reaches_child(&self, name: &str, var: &Variable) -> bool {
        Self::reaches_child_with(&self.inherited_names, name, var)
    }

    fn reaches_child_with(
        inherited_names: &std::cell::OnceCell<Rc<InheritedNames>>,
        name: &str,
        var: &Variable,
    ) -> bool {
        var.exported
            || *var.inherited.get_or_init(|| {
                if !is_identifier(name) {
                    return std::env::var_os(name).is_some();
                }
                Self::inherited_in(inherited_names).in_environment(name)
            })
    }

    fn update_environment_name(&mut self, name: &str, add: bool) {
        let Some(Some(index)) = self.environment_names.get_mut() else {
            self.environment_names.take();
            return;
        };
        let cost = name.len() + size_of::<Box<str>>();
        if add {
            let count = index.stable.len() + index.prefixes.len() + index.added.len();
            let bindings = self.entries.len();
            if index.added.len() < 8
                && count < bindings / 4
                && index.bytes.saturating_add(cost) <= (16 * 1024).max(bindings.saturating_mul(64))
            {
                index.added.push(name.into());
                index.bytes += cost;
                return;
            }
        } else if let Some(at) = index.added.iter().position(|n| n.as_ref() == name) {
            index.added.swap_remove(at);
            index.bytes -= cost;
            return;
        } else if let Some(at) = index.prefixes.iter().position(|n| n.as_ref() == name) {
            index.prefixes.swap_remove(at);
            index.bytes -= cost;
            return;
        }
        // Bulk edits and removals from the stable list rebuild on the next launch.
        self.environment_names.take();
    }

    fn insert(&mut self, name: Box<str>, var: Variable) -> Option<Variable> {
        self.prefix_names.get_mut().take();
        self.long_miss.get_mut().take();
        if is_collate_variable(&name) {
            self.collate_generation = next_collate_generation();
        }
        let was = self
            .entries
            .get(&name)
            .is_some_and(|old| self.reaches_child(&name, old));
        let now = self.reaches_child(&name, &var);
        if was || now {
            self.env_generation = self.env_generation.wrapping_add(1);
        }
        if matches!(self.environment_names.get(), Some(Some(_))) {
            if was != now {
                self.update_environment_name(&name, now);
            }
        } else {
            self.environment_names.take();
        }
        // As with associative arrays, release the old table on the next
        // resize instead of leaving its pages charged to the idle shell.
        let _pages = crate::TransientPages::enter(
            self.entries.len() >= 256 && self.entries.len() == self.entries.capacity(),
        );
        self.entries.insert(name, var)
    }

    fn replace_or_insert(&mut self, name: &str, var: Variable) -> Option<Variable> {
        if !self.entries.contains_key(name) {
            return self.insert(name.into(), var);
        }
        self.prefix_names.get_mut().take();
        self.long_miss.get_mut().take();
        if is_collate_variable(name) {
            self.collate_generation = next_collate_generation();
        }
        let was = self
            .entries
            .get(name)
            .is_some_and(|old| self.reaches_child(name, old));
        let now = self.reaches_child(name, &var);
        if was || now {
            self.env_generation = self.env_generation.wrapping_add(1);
        }
        if matches!(self.environment_names.get(), Some(Some(_))) {
            if was != now {
                self.update_environment_name(name, now);
            }
        } else {
            self.environment_names.take();
        }
        self.entries
            .get_mut(name)
            .map(|slot| std::mem::replace(slot, var))
    }

    fn remove(&mut self, name: &str) -> Option<Variable> {
        let value = self.entries.remove(name)?;
        self.prefix_names.get_mut().take();
        self.long_miss.get_mut().take();
        if is_collate_variable(name) {
            self.collate_generation = next_collate_generation();
        }
        let reached = self.reaches_child(name, &value);
        if reached {
            self.env_generation = self.env_generation.wrapping_add(1);
        }
        if matches!(self.environment_names.get(), Some(Some(_))) {
            if reached {
                self.update_environment_name(name, false);
            }
        } else {
            self.environment_names.take();
        }
        trim_name_table(&mut self.entries);
        Some(value)
    }

    fn value_mut(&mut self, name: &str, allexport: bool) -> Option<&mut Variable> {
        if is_collate_variable(name) {
            self.collate_generation = next_collate_generation();
        }
        let var = self.entries.get_mut(name)?;
        if allexport || Self::reaches_child_with(&self.inherited_names, name, var) {
            self.env_generation = self.env_generation.wrapping_add(1);
        }
        if allexport && !var.exported {
            self.environment_names.take();
            VariablePrefix::invalidate_on_export(self.prefix_names.get_mut(), name);
        }
        Some(var)
    }

    fn append_visible<'a>(&'a self, prefix: &str, listing: NameList, names: &mut Vec<&'a str>) {
        if prefix.len() > 64 * 1024 {
            self.prefix_names.borrow_mut().take();
            self.append_long_visible(prefix, listing, names);
            return;
        }
        if prefix.is_empty() || self.entries.len() < 32 {
            names.extend(self.entries.iter().filter_map(|(key, var)| {
                (var.visible_in(listing) && key.starts_with(prefix)).then_some(key.as_ref())
            }));
            return;
        }
        // Typing another character narrows the preceding match set. Keep keys
        // for just that prefix and check declaration visibility on every query.
        let requested = if listing == NameList::Exported {
            PrefixScope::Exported
        } else {
            PrefixScope::All
        };
        let mut cache = self.prefix_names.borrow_mut();
        if cache.as_ref().is_none_or(|old| {
            !prefix.starts_with(&old.text)
                || (old.scope != PrefixScope::Both && old.scope != requested)
        }) {
            cache.take();
            let mut private_bytes = 0usize;
            let keys = self
                .entries
                .iter()
                .filter_map(|(key, var)| {
                    if !key.starts_with(prefix) {
                        return None;
                    }
                    if !var.exported {
                        private_bytes =
                            private_bytes.saturating_add(key.len() + size_of::<Box<str>>());
                        if requested == PrefixScope::Exported {
                            return None;
                        }
                    }
                    Some(key.clone())
                })
                .collect();
            // A complete, narrow list serves both readers cheaply. A broad one
            // should shed its private names when the caller switches to exports.
            let scope = if private_bytes == 0
                || (requested == PrefixScope::All && private_bytes <= VariablePrefix::SHARED_BYTES)
            {
                PrefixScope::Both
            } else {
                requested
            };
            *cache = Some(VariablePrefix {
                text: prefix.to_owned(),
                keys,
                scope,
            });
        }
        let cached = cache.as_mut().unwrap();
        if cached.text.len() < prefix.len() {
            let mut bytes = 0usize;
            cached.keys.retain(|key| {
                if key.starts_with(prefix) {
                    bytes = bytes.saturating_add(key.len() + size_of::<Box<str>>());
                    true
                } else {
                    false
                }
            });
            if cached.scope == PrefixScope::All && bytes <= VariablePrefix::SHARED_BYTES {
                cached.scope = PrefixScope::Both;
            }
            if cached.keys.capacity() >= 4096 && cached.keys.len() < cached.keys.capacity() / 4 {
                cached.keys.shrink_to_fit();
            }
            prefix.clone_into(&mut cached.text);
        }
        for key in &cached.keys {
            if let Some((key, var)) = self.entries.get_key_value(key)
                && var.visible_in(listing)
            {
                names.push(key.as_ref());
            }
        }
    }

    fn append_long_visible<'a>(
        &'a self,
        prefix: &str,
        listing: NameList,
        names: &mut Vec<&'a str>,
    ) {
        let query = prefix.as_bytes();
        if let Some(miss) = self.long_miss.borrow().as_ref()
            && miss.covers(query)
        {
            if query.len() == miss.min_len
                && let Some((key, variable)) = self.entries.get_key_value(prefix)
                && variable.visible_in(listing)
            {
                names.push(key);
            }
            return;
        }
        let mut miss = Some(NoLongerMatch::default());
        for (key, variable) in &self.entries {
            let bytes = key.as_bytes();
            if bytes.len() <= query.len() {
                if let Some(miss) = &mut miss {
                    miss.min_len = miss.min_len.max(bytes.len());
                }
                if bytes == query && variable.visible_in(listing) {
                    names.push(key);
                }
            } else if bytes.starts_with(query) {
                miss = None;
                if variable.visible_in(listing) {
                    names.push(key);
                }
            } else if let Some(proof) = &mut miss
                && proof.bytes.iter().all(|&(i, b)| bytes[i] == b)
            {
                // Bound the proof even if long keys differ at many positions.
                if proof.bytes.len() == 16 {
                    miss = None;
                } else {
                    let i = bytes.iter().zip(query).position(|(a, b)| a != b).unwrap();
                    proof.bytes.push((i, query[i]));
                }
            }
        }
        if miss.is_some() {
            *self.long_miss.borrow_mut() = miss;
        }
    }

    fn environment_entries(&self) -> impl Iterator<Item = (&str, &Variable)> {
        // Small or densely exported tables are cheaper to walk directly.
        const MIN_BINDINGS: usize = 32;
        let selected = if self.entries.len() < MIN_BINDINGS {
            None
        } else {
            self.environment_names
                .get_or_init(|| {
                    let max_names = self.entries.len() / 4;
                    // Scanning a large private table for every child is costly.
                    // Copy sparse names unless their combined bytes exceed the
                    // cost of visiting roughly one cache line per binding.
                    let budget = (16 * 1024).max(self.entries.len().saturating_mul(64));
                    let mut bytes = 0usize;
                    let mut names = Vec::new();
                    let mut prefixes = Vec::new();
                    for (name, var) in &self.entries {
                        if !self.reaches_child(name, var) {
                            continue;
                        }
                        bytes = bytes.saturating_add(name.len() + size_of::<Box<str>>());
                        if names.len() + prefixes.len() >= max_names || bytes > budget {
                            return None;
                        }
                        if var.origin == BindingOrigin::CommandPrefix && prefixes.len() < 16 {
                            prefixes.push(name.clone());
                        } else {
                            names.push(name.clone());
                        }
                    }
                    // An oversized child environment is assembled again on each
                    // launch. Preserve the name order its merge already needs.
                    if bytes > CHILD_ENVIRONMENT_CACHE_BYTES {
                        names.sort_unstable();
                    }
                    Some(EnvironmentNames {
                        stable: names.into(),
                        prefixes,
                        added: Vec::new(),
                        bytes,
                    })
                })
                .as_ref()
        };
        let mut names = selected
            .into_iter()
            .flat_map(|idx| idx.stable.iter().chain(&idx.prefixes).chain(&idx.added));
        let mut all = selected.is_none().then(|| self.entries.iter());
        std::iter::from_fn(move || {
            if let Some(all) = &mut all {
                all.next()
            } else {
                names
                    .next()
                    .and_then(|name| self.entries.get_key_value(name))
            }
        })
        .map(|(name, var)| (name.as_ref(), var))
    }
}

#[derive(Clone)]
struct ShellPid(u32, libc::pid_t);

impl Default for ShellPid {
    fn default() -> Self {
        Self(std::process::id(), unsafe { libc::getppid() })
    }
}

// Single commands update PIPESTATUS without allocating. Pipelines reuse the
// storage for stages beyond the first.
#[derive(Clone, Default)]
pub struct PipelineStatus {
    substitution_prefix: bool,
    first: Option<u8>,
    rest: Vec<u8>,
}

impl PipelineStatus {
    pub fn single(&mut self, code: u8) {
        self.substitution_prefix = false;
        self.first = Some(code);
        self.rest.clear();
    }
    pub fn push(&mut self, code: u8) {
        self.substitution_prefix = false;
        if self.first.is_none() {
            self.first = Some(code);
        } else {
            self.rest.push(code);
        }
    }
    pub fn clear(&mut self) {
        self.substitution_prefix = false;
        self.first = None;
        self.rest.clear();
    }
}

#[derive(Clone)]
pub(crate) struct Function {
    pub definition: Rc<FunctionDefinition>,
    pub source: Rc<str>,
}

#[derive(Clone, Default)]
struct DirectoryVisits {
    paths: Vec<PathBuf>,
    current: usize,
}

impl DirectoryVisits {
    fn record(&mut self, from: Option<PathBuf>, to: &Path) {
        self.paths.truncate(self.current + 1);
        if let Some(from) = from
            && self.paths.last() != Some(&from)
        {
            self.paths.push(from);
        }
        self.paths.push(to.to_owned());
        if self.paths.len() > 128 {
            self.paths.drain(..self.paths.len() - 128);
        }
        self.current = self.paths.len() - 1;
    }
}

#[derive(Clone)]
pub(crate) enum DebugArguments {
    Positional(Positional),
    // An ordinary argumentless source shares the name already on BASH_SOURCE.
    // Only expanding a debug array needs its owned string representation.
    Filename(Rc<str>, std::cell::OnceCell<[String; 1]>),
}

impl DebugArguments {
    fn as_slice(&self) -> &[String] {
        match self {
            Self::Positional(args) => args.as_slice(),
            Self::Filename(name, values) => values.get_or_init(|| [name.to_string()]),
        }
    }
}

#[derive(Clone, Default)]
pub struct Session {
    // Only changed variables are stored here. Simple commands inherit the
    // original process environment without building a copy on startup.
    variables: Variables,
    // An emptied prefix-assignment table kept for reuse. `IFS= read -r l` in
    // a loop would otherwise allocate and free a hash table per command.
    spare_bindings: HashMap<String, Option<Variable>>,
    listed_environment: std::cell::OnceCell<Rc<HashMap<OsString, OsString>>>,
    inherited_path: std::cell::OnceCell<OsString>,
    inherited_scalars: std::cell::OnceCell<Box<[std::cell::OnceCell<Option<String>>; 13]>>,
    inherited_characters: std::cell::OnceCell<CharacterLocale>,
    effective_time_locale: Option<Rc<str>>,
    inherited_funcnest: std::cell::OnceCell<u32>,
    pub(crate) prefix_ifs: Option<Rc<str>>,
    dynamic: dynamic::Dynamic,
    groups_unset: bool,
    funcname_unset: bool,
    argv0_unset: bool,
    word_breaks_unset: bool,
    word_breaks: Option<String>,
    has_namerefs: bool,
    // First live local scope that copied an inherited byte value per name.
    inherited_bytes_locals: Option<Box<HashMap<String, usize>>>,
    referenced_globignore: Option<Box<ReferencedGlobIgnore>>,
    reference_depth: std::cell::Cell<u8>,
    opt_offset: usize,
    logical_cwd: std::cell::OnceCell<PathBuf>,
    dir_stack: Vec<String>,
    visits: Option<Rc<DirectoryVisits>>,
    shell_pid: ShellPid,
    pub(crate) started_at: i64,
    pub interactive: bool,
    pub(crate) interactive_invocation: bool,
    pub login: bool,
    pub posix: bool,
    pub privileged: bool,
    pub physical: bool,
    pub keyword: bool,
    pub logout_started: bool,
    pub allexport: bool,
    pub noexec: bool,
    pub ignoreeof: bool,
    pub ignoreeof_limit: usize,
    pub xtrace: bool,
    pub(crate) trace_fd: Option<std::os::fd::RawFd>,
    // The caller's sink a persistent prefix releases after its command. A
    // permanent redirection of that number in the body cancels the release.
    pub(crate) owed_trace_release: Option<std::os::fd::RawFd>,
    pub onecmd: bool,
    pub subshell_depth: u32,
    // The user-visible counter can be assigned without changing job control or exec decisions.
    subshell_offset: i64,
    // A command substitution inherits the enclosing parentheses or pipeline
    // flag. A newly forked compound command establishes its own context.
    pub(crate) parenthesized_subshell: bool,
    pub(crate) pipeline_subshell: bool,
    pub(crate) private_line_input: bool,
    pub(crate) substitution_shell: bool,
    // The outermost nested input reader determines the result of DISCARD.
    pub(crate) discard_status: Option<u8>,
    pub histexpand: bool,
    pub emacs: bool,
    pub vi: bool,
    pub history_enabled: bool,
    pub(crate) history_capacity: Option<usize>,
    pub verbose: bool,
    pub(crate) history: Option<Rc<crate::history::Entries>>,
    pub(crate) history_expansion: Option<Box<crate::history::expand::Memory>>,
    pub(crate) initial_history: Option<Rc<crate::history::InitialJournal>>,
    pub command_number: usize,
    pub(crate) evaluating: bool,
    pub(crate) trace_depth: u32,
    pub(crate) signal_line: Option<usize>,
    pub(crate) assigned_lineno: Option<i64>,
    pub(crate) fixed_lineno: bool,
    pub command_string: bool,
    pub(crate) command_string_option: bool,
    pub(crate) command_string_at_end: bool,
    pub(crate) execution_string: Option<Rc<String>>,
    pub(crate) source_set_args: bool,
    pub command_history_expansion: bool,
    pub stdin_script: bool,
    pub tested_depth: u32,
    pub(crate) tested_eval: bool,
    pub errexit: bool,
    pub(crate) startup_errexit_suspended: bool,
    pub errtrace: bool,
    pub functrace: bool,
    pub nounset: bool,
    pub pipefail: bool,
    pub pipe_status: PipelineStatus,
    pub stdin_redirected: bool,
    pub stdin_replaced: bool,
    pub noglob: bool,
    pub noclobber: bool,
    pub shopt: options::ShellOptions,
    pub(crate) external_env_generation: std::cell::Cell<(u64, u64)>,
    pub(crate) external_env: std::cell::RefCell<Option<Rc<crate::execute::Environment>>>,
    pub(crate) external_command_env: std::cell::RefCell<Option<Rc<crate::execute::Environment>>>,
    env_scope_generation: u64,
    pub(crate) eval_cache: crate::input::EvalCache,
    pub regex: [Vec<Rc<crate::test_expression::Compiled>>; 2],
    pub(crate) coprocesses: Vec<Rc<crate::execute::coprocess::Coprocess>>,
    pub substitutions: crate::execute::process_substitution::Substitutions,
    pub jobs: crate::jobs::Jobs,
    pub traps: crate::traps::Traps,
    pub hashes: crate::execute::hash::Table,
    pub(crate) substitution_path: bool,
    pub(crate) pending_path: Option<Box<SubstitutionPath>>,
    pub last_background: Option<libc::pid_t>,
    pub arg0: String,
    pub(crate) last_argument: Option<String>,
    pub(crate) positional: Positional,
    pub source_depth: u32,
    pub function_depth: u32,
    pub(crate) substitution_scopes: u32,
    pub function_names: Vec<String>,
    pub source_names: Vec<Rc<str>>,
    default_function_source: Option<Rc<str>>,
    pub current_command: Option<crate::parser::Location>,
    pub debug_args: Vec<DebugArguments>,
    pub debug_base: std::cell::OnceCell<Vec<String>>,
    pub traced_functions: std::collections::BTreeSet<String>,
    pub call_lines: Vec<usize>,
    function_environment: HashMap<String, functions::Export>,
    pub loop_depth: u32,
    pub parent_loop_in_subshell: bool,
    pub editor_kill: crate::editor::KillRing,
    pub(crate) command_watch: Option<crate::editor::correction::Watch>,
    pub editor_queue: std::collections::VecDeque<u8>,
    pub editor_discard_paste: Option<u8>,
    // An INT trap can resume evaluation without propagating Flow::Unwind.
    pub(crate) input_interrupted: bool,
    pub bindings: crate::editor::bindings::Bindings,
    pub disabled_builtins: std::collections::BTreeSet<String>,
    pub aliases: crate::alias::Aliases,
    pub completions: crate::completion_spec::Registry,
    pub readonly_functions: std::collections::BTreeSet<String>,
    pub(crate) functions: functions::FunctionTable,
    locals: Vec<Bindings>,
}

pub(crate) struct RedirectIfs {
    target: Cow<'static, str>,
    previous_marker: Option<bool>,
    value: String,
}

#[derive(Clone)]
pub(crate) struct SubstitutionPath {
    name: String,
    previous: Option<Variable>,
}

// Calendar-locale variables in the order `time_locale_after` reads them.
const LOCALE_KEYS: [&str; 3] = ["LC_ALL", "LC_TIME", "LANG"];

#[derive(Clone, Default)]
pub struct Bindings {
    // A shadowed outer tracer retains ownership until its scope is restored.
    trace_fd: Option<std::os::fd::RawFd>,
    time_locale: Option<Rc<str>>,
    // Locale variables in prefix order. GNU restores them in reverse.
    locale_order: [&'static str; 3],
    variables: HashMap<String, Option<Variable>>,
    prefix_ifs: Option<Rc<str>>,
    opt_offset: Option<usize>,
    temporary: bool,
    set_options: Option<u32>,
    posix_settings: Option<PosixSettings>,
}

// Decide the calendar locale after one setlocale event. `get` reads LC_ALL,
// LC_TIME or LANG by index, and is called only for the values GNU consults, so
// a nameref to a dynamic variable advances it no more often. `known` is a
// selection that was in effect before and needs no new validation.
fn time_locale_after<'a>(
    effective: Option<&str>,
    changed: Option<&str>,
    known: Option<&Rc<str>>,
    get: &mut dyn FnMut(usize, bool) -> Option<Cow<'a, str>>,
) -> Option<Rc<str>> {
    // A hook first reads its own variable. LC_ALL and LANG then come from the
    // copies that read updated, while LC_TIME is read again.
    let own = changed.and_then(|c| LOCALE_KEYS.iter().position(|k| *k == c));
    let own_value = own.map(|i| get(i, true));
    // A borrowed or missing value comes from a plain variable, so reading
    // LC_TIME again would return the same value.
    let mut read = |i: usize| match &own_value {
        Some(value) if own == Some(i) && (i != 1 || !matches!(value, Some(Cow::Owned(_)))) => {
            value.clone()
        }
        _ => get(i, false),
    };
    let lc_all = read(0).filter(|s| !s.is_empty());
    let lc_time = if lc_all.is_none() {
        read(1).filter(|s| !s.is_empty())
    } else {
        None
    };
    // LANG as read, including an empty value.
    let mut lang = (lc_all.is_none() && lc_time.is_none()).then(|| read(2));
    let selected = lc_all
        .as_deref()
        .or(lc_time.as_deref())
        .or(lang
            .as_ref()
            .and_then(|v| v.as_deref())
            .filter(|s| !s.is_empty()))
        .unwrap_or("C");
    if effective == Some(selected) {
        return None;
    }
    if let Some(known) = known.filter(|k| k.as_ref() == selected) {
        return Some(known.clone());
    }
    if crate::shell_time::valid_locale(selected) {
        return Some(Rc::from(selected));
    }
    // Only a non-empty invalid LC_ALL, or LC_TIME while LC_ALL is unset or
    // empty, emits a setlocale warning. Changing LANG or clearing LC_ALL
    // retries LC_TIME silently.
    let warn_category = match changed {
        Some("LC_ALL") if lc_all.is_some() => Some("LC_ALL"),
        Some("LC_TIME") if lc_all.is_none() && lc_time.is_some() => Some("LC_TIME"),
        _ => None,
    };
    if let Some(category) = warn_category {
        // GNU reads LC_TIME once more for the message. LC_ALL is its copy.
        let shown = if category == "LC_TIME" {
            read(1).filter(|s| !s.is_empty())
        } else {
            None
        };
        let shown = shown.as_deref().unwrap_or(selected);
        diagnostic!("warning: setlocale: {category}: cannot change locale ({shown})");
    }
    // LANG establishes a new base before a category override is retried.
    // Clearing/unsetting LC_ALL likewise falls back to a valid LANG.
    if matches!(changed, Some("LANG" | "LC_ALL"))
        && lc_all.is_none()
        && let Some(base) = lang
            .get_or_insert_with(|| read(2))
            .as_deref()
            .filter(|s| crate::shell_time::valid_locale(s))
    {
        return Some(Rc::from(base));
    }
    if effective.is_none() {
        let inherited = LOCALE_KEYS
            .into_iter()
            .find_map(|key| std::env::var(key).ok().filter(|v| !v.is_empty()));
        return Some(Rc::from(
            inherited
                .as_deref()
                .filter(|n| crate::shell_time::valid_locale(n))
                .unwrap_or("C"),
        ));
    }
    None
}

impl Bindings {
    // Record the binding order of a calendar-locale variable.
    pub(crate) fn note_locale_variable(&mut self, name: &str) {
        if let Some(key) = LOCALE_KEYS.into_iter().find(|&key| key == name)
            && !self.locale_order.contains(&key)
            && let Some(slot) = self.locale_order.iter_mut().find(|k| k.is_empty())
        {
            *slot = key;
        }
    }
}

#[derive(Clone, Copy)]
struct PosixSettings {
    expand_aliases: bool,
    inherit_errexit: bool,
    interactive_comments: bool,
    shift_verbose: bool,
    sourcepath: bool,
}

enum DirectoryError {
    Assignment(io::Error),
    Binding(io::Error),
    NoPath(io::Error),
    Other(io::Error),
}

impl From<io::Error> for DirectoryError {
    fn from(e: io::Error) -> Self {
        Self::Other(e)
    }
}

pub(crate) enum MemoryInput<'a> {
    Read(read::Options<'a>, &'a str, u8),
    Mapfile(mapfile::Options<'a>, &'a [u8]),
}

impl MemoryInput<'_> {
    pub(crate) fn run(self, session: &mut Session, name: &str, last: u8) -> crate::Flow {
        match self {
            Self::Read(opts, line, status) => {
                read::assign_fields(session, &opts, line, &[], status)
            }
            Self::Mapfile(opts, bytes) => {
                mapfile::run_parsed(session, name, opts, last, Some((0, bytes)), None)
            }
        }
    }
}

impl Session {
    /// Fork a copy that can run shell code. Reset inherited traps and waitable
    /// process substitutions only in the child. The caller configures job control
    /// and descriptors before running the command and exiting the child.
    pub(crate) fn fork_shell(&mut self) -> io::Result<libc::pid_t> {
        self.fork_shell_then(|_| {})
    }

    /// Like `fork_shell`, running `child` first in the child to set its own
    /// signal dispositions, such as an asynchronous command's ignored SIGINT.
    pub(crate) fn fork_shell_then(
        &mut self,
        child: impl FnOnce(&mut Self),
    ) -> io::Result<libc::pid_t> {
        crate::editor::probe::join_workers();
        // The child starts with the parent's handlers, which only set a flag.
        // A signal sent to it before `after_fork` and `child` set the
        // dispositions would be recorded and then discarded with the inherited
        // flags. Hold every signal until then, so that the kernel delivers it
        // afterwards.
        let mut all = unsafe { std::mem::zeroed() };
        unsafe { crate::sys::sigfillset(&mut all) };
        let _held = crate::traps::SignalMask::block(&all)?;
        match unsafe { libc::fork() } {
            -1 => Err(io::Error::last_os_error()),
            0 => {
                // The child can expand the current word before reading another
                // statement. Keep its syntax context as trap execution ends.
                if self.traps.in_action()
                    && let Some(command) = &mut self.current_command
                {
                    command.inherit_trap_aliases();
                }
                self.traps.after_fork(self.errtrace, self.functrace);
                crate::execute::fd::discard_parent_redirects(self);
                self.substitutions.after_fork();
                child(self);
                Ok(0)
            }
            pid => Ok(pid),
        }
    }

    pub(crate) fn prefix_append_case(&self, name: &str, text: String) -> String {
        self.convert_case(text, self.variables.get(name).and_then(|v| v.letter_case))
    }
    fn convert_case(&self, text: String, letter_case: Option<LetterCase>) -> String {
        match letter_case {
            Some(mode) => mode.convert(text, || self.character_locale()),
            None => text,
        }
    }

    pub(crate) fn tilde_home(&self) -> Option<Cow<'_, str>> {
        self.scalar_setting("HOME")
            .or_else(|| crate::word::account_home().map(Cow::Owned))
    }

    /// Preserve the slash from ~/ even when HOME is empty. Additional
    /// slashes in the suffix are still relative to the expanded home.
    pub(crate) fn tilde_path(&self, suffix: &str) -> Option<PathBuf> {
        let home = self.tilde_home()?;
        let parent = if home.is_empty() { "/" } else { home.as_ref() };
        Some(Path::new(parent).join(suffix.trim_start_matches('/')))
    }

    /// A personal configuration path must never become relative through an
    /// explicitly empty HOME. An unset HOME uses the account directory.
    pub(crate) fn personal_home(&self) -> Option<Cow<'_, str>> {
        self.tilde_home().filter(|h| !h.is_empty())
    }

    pub(crate) fn locale_category(&self, category: &str) -> Option<Cow<'_, str>> {
        ["LC_ALL", category, "LANG"]
            .into_iter()
            .find_map(|key| self.scalar_setting(key).filter(|s| !s.is_empty()))
    }

    // GNU's locale hooks look a variable up by name and do not follow a
    // reference to an array element, so it reads as unset and its subscript
    // is never evaluated.
    fn locale_setting(&self, name: &str) -> Option<Cow<'_, str>> {
        if !self.is_nameref(name) {
            return self.scalar_setting(name);
        }
        // Resolve the chain once and read its final target directly.
        match self.reference_name(name) {
            Ok(target) if target.contains('[') => None,
            Ok(target) => self.scalar_setting(&target),
            Err(_) => self.scalar_setting(name),
        }
    }

    pub(crate) fn time_locale_variable(name: &str) -> bool {
        matches!(name, "LANG" | "LC_ALL" | "LC_TIME")
    }

    pub(crate) fn time_locale(&self) -> Cow<'_, str> {
        self.effective_time_locale
            .as_deref()
            .map(Cow::Borrowed)
            .or_else(|| self.locale_category("LC_TIME"))
            .unwrap_or("C".into())
    }

    fn refresh_time_locale(&mut self, changed: Option<&str>) {
        let next = time_locale_after(
            self.effective_time_locale.as_deref(),
            changed,
            None,
            &mut |i, _| self.locale_setting(LOCALE_KEYS[i]),
        );
        if let Some(next) = next {
            self.effective_time_locale = Some(next);
        }
    }

    // GNU restores every value of a scope, then runs each restored locale
    // variable's setlocale hook in turn, the last prefix assignment or local
    // declaration first. LC_TIME is read live, while LC_ALL and LANG come from
    // copies that only their own hook updates. LC_ALL and LANG establish a
    // base and retry LC_TIME silently. A restored invalid LC_TIME warns, and a
    // failure keeps the locale that was in effect during the command.
    fn restore_time_locale(
        &mut self,
        during: [Option<Cow<'static, str>>; 3],
        restored: [bool; 3],
        before: Option<Rc<str>>,
        order: [&'static str; 3],
    ) {
        // A binding unset during the command has already been restored. One
        // with no recorded order falls back to LC_ALL, LANG, LC_TIME.
        let mut steps = order.map(|key| {
            let present = LOCALE_KEYS
                .iter()
                .position(|k| *k == key)
                .is_some_and(|i| restored[i]);
            if present { key } else { "" }
        });
        if order.iter().all(|key| key.is_empty()) {
            steps = ["LC_TIME", "LANG", "LC_ALL"].map(|key| {
                let i = LOCALE_KEYS.iter().position(|k| *k == key).unwrap_or(0);
                if restored[i] { key } else { "" }
            });
        }
        let mut effective = self.effective_time_locale.clone();
        // Copies of LC_ALL and LANG: the value during the command until the
        // variable's own hook reads the restored one.
        let mut during = during;
        let mut copies: [Option<Option<Cow<'_, str>>>; 3] =
            std::array::from_fn(|j| (restored[j] && j != 1).then(|| during[j].take()));
        for key in steps.into_iter().rev().filter(|key| !key.is_empty()) {
            // Values are read only when GNU's hook would read them.
            let next = time_locale_after(
                effective.as_deref(),
                Some(key),
                before.as_ref(),
                &mut |j, own| match &copies[j] {
                    Some(copy) if !own => copy.clone(),
                    _ => {
                        let value = self.locale_setting(LOCALE_KEYS[j]);
                        if own && j != 1 {
                            copies[j] = Some(value.clone());
                        }
                        value
                    }
                },
            );
            if let Some(next) = next {
                effective = Some(next);
            }
        }
        self.effective_time_locale = effective;
    }

    pub(crate) fn numeric_locale(&self) -> tonari_time_locales::numeric::Numeric {
        self.locale_category("LC_NUMERIC")
            .as_deref()
            .map(tonari_time_locales::numeric::find)
            .unwrap_or(tonari_time_locales::numeric::C)
    }

    pub(crate) fn ascii_quoting(&self) -> bool {
        self.locale_category("LC_CTYPE")
            .is_some_and(|name| matches!(name.as_ref(), "C" | "POSIX"))
    }

    pub(crate) fn pattern_locale_overridden(&self) -> bool {
        ["LANG", "LC_ALL", "LC_COLLATE", "LC_CTYPE"]
            .iter()
            .any(|key| self.variables.contains_key(*key))
    }

    pub(crate) fn case_match_locale(&self) -> Option<CharacterLocale> {
        self.shopt.nocasematch.then(|| self.character_locale())
    }

    pub(crate) fn stable_character_locale(&self) -> Option<CharacterLocale> {
        // A nameref subscript may read RANDOM or refer to another dynamic value.
        CHARACTER_LOCALE_NAMES
            .iter()
            .all(|name| {
                self.variables
                    .get(*name)
                    .is_none_or(|v| !v.nameref && !v.dynamic && v.elements.is_none())
            })
            .then(|| self.character_locale())
    }

    pub(crate) fn character_locale(&self) -> CharacterLocale {
        if !CHARACTER_LOCALE_NAMES
            .iter()
            .any(|name| self.variables.contains_key(*name))
        {
            return *self.inherited_characters.get_or_init(|| {
                let name = CHARACTER_LOCALE_NAMES
                    .iter()
                    .find_map(|k| std::env::var(k).ok().filter(|s| !s.is_empty()));
                CharacterLocale::from_name(name.as_deref().unwrap_or(""))
            });
        }
        let name = CHARACTER_LOCALE_NAMES
            .iter()
            .find_map(|name| self.scalar_setting(name).filter(|s| !s.is_empty()));
        CharacterLocale::from_name(name.as_deref().unwrap_or(""))
    }

    pub fn variable_names(&self, prefix: &str) -> Vec<String> {
        self.visible_names(prefix, NameList::Assigned)
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    pub(crate) fn exported_names(&self, prefix: &str) -> Vec<String> {
        let mut names: Vec<_> = self
            .visible_inherited_names(prefix, NameList::Exported)
            .collect();
        self.variables
            .append_visible(prefix, NameList::Exported, &mut names);
        // Bash also walks the enclosing scopes for visible exported bindings.
        for scope in &self.locals {
            names.extend(scope.variables.iter().filter_map(|(name, saved)| {
                let exported = || {
                    saved.as_ref().map_or_else(
                        || {
                            self.listed_environment()
                                .contains_key(std::ffi::OsStr::new(name))
                        },
                        |v| v.visible_in(NameList::Exported),
                    )
                };
                (name.starts_with(prefix) && exported()).then_some(name.as_str())
            }));
        }
        names.sort_unstable();
        names.dedup();
        names.into_iter().map(str::to_owned).collect()
    }

    pub(crate) fn parameter_names(&self, prefix: &str) -> Vec<String> {
        self.visible_names(prefix, NameList::Parameter(self.function_depth))
            .into_iter()
            .map(str::to_owned)
            .collect()
    }

    // Bulk variable output repeatedly looks up inherited values. The process
    // environment is immutable for this session and shell bindings overlay it.
    fn listed_environment(&self) -> &HashMap<OsString, OsString> {
        self.listed_environment
            .get_or_init(|| Rc::new(std::env::vars_os().collect()))
    }

    fn inherited_assigned_name(&self, name: &str) -> bool {
        match name {
            "COMP_WORDBREAKS" => !self.word_breaks_unset,
            "BASH_EXECUTION_STRING" => self.execution_string.is_some(),
            "FUNCNAME" => !self.funcname_unset && self.in_function(),
            "OLDPWD" => std::env::var_os(name).is_some(),
            "PIPESTATUS" => self.pipe_status.first.is_some(),
            _ => self
                .variables
                .inherited_variable_names()
                .binary_search_by(|key| key.as_ref().cmp(name))
                .is_ok(),
        }
    }

    fn visible_inherited_names<'a, 'p>(
        &'a self,
        prefix: &'p str,
        listing: NameList,
    ) -> impl Iterator<Item = &'a str> + use<'a, 'p> {
        let base = self.variables.inherited_variable_names();
        let start = base.partition_point(|key| key.as_ref() < prefix);
        base[start..]
            .iter()
            .take_while(move |key| key.starts_with(prefix))
            .map(|key| key.as_ref())
            .filter(move |key| {
                if listing == NameList::Exported {
                    // Imported names retain their export attribute independently
                    // of the current value of synthesized variables such as FUNCNAME.
                    return !self.variables.contains_key(*key)
                        && (*key == "PWD"
                            || self
                                .listed_environment()
                                .contains_key(std::ffi::OsStr::new(*key)));
                }
                !(self.variables.contains_key(*key)
                    || *key == "FUNCNAME"
                        && (self.funcname_unset
                            || listing != NameList::Declared && !self.in_function())
                    || *key == "OLDPWD"
                        && listing != NameList::Declared
                        && std::env::var_os("OLDPWD").is_none()
                    || *key == "PIPESTATUS"
                        && listing != NameList::Declared
                        && self.pipe_status.first.is_none())
            })
            .chain(
                [
                    ("COMP_WORDBREAKS", !self.word_breaks_unset),
                    ("BASH_EXECUTION_STRING", self.execution_string.is_some()),
                ]
                .into_iter()
                .filter_map(move |(key, active)| {
                    (listing != NameList::Exported
                        && active
                        && key.starts_with(prefix)
                        && !self.variables.contains_key(key))
                    .then_some(key)
                }),
            )
    }

    pub(crate) fn first_variable_hint(
        &self,
        prefix: &str,
        waiting: &dyn Fn() -> bool,
    ) -> Option<String> {
        let listing = NameList::Assigned;
        let mut best = self.visible_inherited_names(prefix, listing).min();
        let until = std::time::Instant::now() + std::time::Duration::from_millis(4);
        for (i, (name, var)) in self.variables.iter().enumerate() {
            if i.is_multiple_of(128) && (waiting() || std::time::Instant::now() >= until) {
                return None;
            }
            if name.starts_with(prefix)
                && var.visible_in(listing)
                && best.is_none_or(|old| name.as_ref() < old)
            {
                best = Some(name);
            }
        }
        best.filter(|s| s.len() <= 4096).map(str::to_owned)
    }

    fn visible_names<'a>(&'a self, prefix: &str, listing: NameList) -> Vec<&'a str> {
        let mut names: Vec<_> = self.visible_inherited_names(prefix, listing).collect();
        self.variables.append_visible(prefix, listing, &mut names);
        names.sort_unstable();
        names.dedup();
        names
    }

    pub fn shell_pid(&self) -> u32 {
        self.shell_pid.0
    }

    fn assignment_failure(
        &self,
        name: &str,
        error: &'static str,
        readonly_status: u8,
    ) -> crate::Flow {
        if error == READONLY {
            return crate::Flow::Continue(readonly_status);
        }
        if self.reference_name(name).is_ok_and(|target| {
            let base = array::subscript(&target).map_or(target.as_ref(), |(base, _)| base);
            self.integer(base)
        }) {
            crate::Flow::Discard(1)
        } else {
            crate::Flow::Continue(1)
        }
    }

    fn memory_array_target(&self, name: &str) -> bool {
        is_identifier(name)
            && Self::ordinary_assignment(name)
            && !self.protected_array(name)
            && self.variables.get(name).map_or_else(
                || !dynamic::integer_attribute(name),
                |v| {
                    !v.readonly
                        && !v.integer
                        && !v.nameref
                        && !v.dynamic
                        && v.associative().is_none()
                },
            )
    }

    pub(crate) fn memory_input<'a>(
        &self,
        read: bool,
        args: &'a [String],
        bytes: &'a [u8],
        read_redirect_word: bool,
    ) -> Option<MemoryInput<'a>> {
        if read {
            read::prepare_memory(self, args, bytes, read_redirect_word)
        } else {
            mapfile::prepare_memory(self, args, bytes)
        }
    }

    pub fn read(
        &mut self,
        args: &[String],
        here: Option<(i32, &[u8])>,
        status: u8,
        redirect_word: bool,
        sizes: Option<&mut LineSizes>,
    ) -> crate::Flow {
        read::run(self, args, here, status, redirect_word, sizes, false)
    }

    pub(crate) fn read_line(
        &mut self,
        args: &[String],
        status: u8,
        sizes: &mut LineSizes,
    ) -> crate::Flow {
        read::run(self, args, None, status, false, Some(sizes), true)
    }

    pub fn shift(&mut self, args: &[String], stage: bool) -> crate::Flow {
        let args = match args.split_first() {
            Some((flag, rest)) if flag == "--" => rest,
            _ => args,
        };
        let count = args
            .first()
            .map_or(Some(1), |s| crate::builtins::integer_operand(s));
        let Some(count) = count else {
            diagnostic!("shift: {}: numeric argument required", args[0]);
            return crate::Flow::Continue(2);
        };
        if args.len() > 1 {
            diagnostic!("shift: too many arguments");
            return crate::execute::discard_arguments(self, stage);
        }
        if count < 0 || count as u64 > self.positional.len() as u64 {
            if count < 0 || self.shopt.shift_verbose {
                diagnostic!("shift: {count}: shift count out of range");
            }
            return crate::Flow::Continue(1);
        }
        if count > 0 {
            self.positional.advance(count as usize);
        }
        crate::Flow::Continue(0)
    }

    pub(crate) fn collate_generation(&self) -> Option<u64> {
        // A nameref can select a different locale when its target changes.
        (!(self.has_namerefs
            && ["LC_ALL", "LC_COLLATE", "LANG"]
                .iter()
                .any(|name| self.is_nameref(name))))
        .then_some(self.variables.collate_generation)
    }

    pub(crate) fn env_generation(&self) -> (u64, u64) {
        (self.variables.env_generation, self.env_scope_generation)
    }

    pub(super) fn bump_env_scope(&mut self) {
        self.env_scope_generation = self.env_scope_generation.wrapping_add(1);
    }

    pub(super) fn in_function(&self) -> bool {
        self.function_depth > self.substitution_scopes
    }

    // A declared name, including one without a value such as `declare -a n`.
    pub(crate) fn declared(&self, name: &str) -> bool {
        let Ok(target) = self.reference_name(name) else {
            return false;
        };
        self.variables.get(target.as_ref()).map_or_else(
            || {
                self.declared_variable(&target, false)
                    .is_some_and(|v| v.declared)
            },
            |v| v.declared && !v.nameref,
        )
    }

    pub fn is_nameref(&self, name: &str) -> bool {
        self.has_namerefs && self.variables.get(name).is_some_and(|v| v.nameref)
    }

    pub(crate) fn valid_reference_target(name: &str) -> bool {
        is_identifier(name)
            || array::subscript(name).is_some_and(|(base, index)| {
                is_identifier(base)
                    && !index.is_empty()
                    && (index.bytes().all(crate::word::is_name_char)
                        || crate::parser::index_end(&name[base.len()..]).ok()
                            == Some(name.len() - base.len()))
            })
    }

    pub(crate) fn assign_for_reference(
        &mut self,
        name: &str,
        value: String,
    ) -> Result<(), &'static str> {
        if !Self::valid_reference_target(&value) {
            return Err("invalid name reference");
        }
        // A for-loop retargets the last reference, even if its target is readonly.
        let mut current = name;
        for _ in 0..NAMEREF_LIMIT {
            if let Some(next) = self
                .variables
                .get(current)
                .and_then(|v| v.value.as_deref())
                .filter(|next| self.is_nameref(next))
            {
                current = next;
                continue;
            }
            if value == current {
                return Err("nameref variable self references not allowed");
            }
            let key = if current == name {
                Cow::Borrowed(name)
            } else {
                Cow::Owned(current.to_owned())
            };
            let var = self
                .variables
                .get_mut(key.as_ref())
                .expect("existing name reference");
            if var.readonly {
                return Err(crate::session::READONLY);
            }
            *var.scalar_mut() = Some(value);
            var.mark_assigned();
            return Ok(());
        }
        Err(self.reference_limit_error(current, false))
    }

    pub fn reference_name<'a>(&self, name: &'a str) -> Result<Cow<'a, str>, &'static str> {
        self.scoped_reference_name(name, false)
    }

    pub(crate) fn read_reference_name<'a>(&self, name: &'a str) -> Option<Cow<'a, str>> {
        match self.reference_name(name) {
            Ok(target) => Some(target),
            Err(error) => {
                diagnostic!("warning: {name}: {error}");
                None
            }
        }
    }

    fn scoped_reference_name<'a>(
        &self,
        name: &'a str,
        global: bool,
    ) -> Result<Cow<'a, str>, &'static str> {
        if !self.has_namerefs {
            return Ok(Cow::Borrowed(name));
        }
        let split = |s: &str| {
            array::subscript(s)
                .map(|(base, _)| base.len())
                .unwrap_or(s.len())
        };
        let (mut base, mut suffix) = name.split_at(split(name));
        for depth in 0..NAMEREF_LIMIT {
            let target = self
                .scoped_variable(base, global)
                .filter(|v| v.nameref)
                .and_then(|v| v.value.as_deref())
                .filter(|s| !s.is_empty());
            let Some(target) = target else {
                return Ok(if depth == 0 {
                    Cow::Borrowed(name)
                } else if suffix.is_empty() {
                    Cow::Owned(base.to_owned())
                } else {
                    Cow::Owned(format!("{base}{suffix}"))
                });
            };
            let (next, index) = target.split_at(split(target));
            if !index.is_empty() {
                if !suffix.is_empty() {
                    return Err("invalid indexed name reference");
                }
                suffix = index;
            }
            base = next;
        }
        Err(self.reference_limit_error(base, global))
    }

    #[cold]
    fn reference_limit_error(&self, last: &str, global: bool) -> &'static str {
        let mut current = last;
        for _ in 0..NAMEREF_LIMIT {
            let Some(target) = self
                .scoped_variable(current, global)
                .filter(|var| var.nameref)
                .and_then(|var| var.value.as_deref())
            else {
                break;
            };
            current = array::subscript(target).map_or(target, |(base, _)| base);
            if current == last {
                return "circular name reference";
            }
        }
        "name reference depth limit exceeded"
    }

    pub(crate) fn watch_redirect_ifs(&mut self) -> RedirectIfs {
        let value = self.bound_ifs().into_owned();
        let target = self.reference_name("IFS").unwrap_or(Cow::Borrowed("IFS"));
        let previous_marker = self
            .variables
            .get_mut(target.as_ref())
            .filter(|var| !var.dynamic && var.elements.is_none())
            .map(|var| std::mem::replace(&mut var.unwritten_redirect_ifs, true));
        RedirectIfs {
            target,
            previous_marker,
            value,
        }
    }

    pub(crate) fn redirect_ifs_unwritten(&mut self, watch: RedirectIfs) -> bool {
        if let Some(previous) = watch.previous_marker {
            let Some(var) = self.variables.get_mut(watch.target.as_ref()) else {
                return false;
            };
            // Locals and command prefixes restore the caller's marker. A
            // global assignment can reach that binding while it is shadowed.
            let untouched = var.unwritten_redirect_ifs;
            var.unwritten_redirect_ifs &= previous;
            // Promoting the binding to an array preserves an earlier scalar write.
            if !untouched {
                return false;
            }
            if !var.dynamic && var.elements.is_none() {
                return self
                    .reference_name("IFS")
                    .is_ok_and(|name| name == watch.target);
            }
        }
        // An array supplies only the selected element (zero for its scalar
        // value). Promoting a scalar or writing a sibling can leave it intact.
        self.ifs() == watch.value
    }

    pub(crate) fn ifs(&self) -> Cow<'_, str> {
        if let Some(ifs) = &self.prefix_ifs {
            return Cow::Borrowed(ifs);
        }
        self.bound_ifs()
    }

    fn bound_ifs(&self) -> Cow<'_, str> {
        self.scalar_setting("IFS")
            .unwrap_or(Cow::Borrowed(crate::word::DEFAULT_IFS))
    }

    // Ordinary shell-authored scalars can be inspected without copying their value.
    #[inline(never)]
    pub(crate) fn scalar_setting(&self, name: &str) -> Option<Cow<'_, str>> {
        match self.variables.get(name) {
            Some(var) if !var.nameref && !var.dynamic && var.elements.is_none() => {
                return var.value.as_deref().map(Cow::Borrowed);
            }
            None => {
                let slot = match name {
                    "HISTSIZE" => Some(0),
                    "HISTCONTROL" => Some(1),
                    "HISTIGNORE" => Some(2),
                    "histchars" => Some(3),
                    "HOME" => Some(4),
                    "PROMPT_DIRTRIM" => Some(5),
                    "TMOUT" => Some(6),
                    "TZ" => Some(7),
                    "LC_TIME" => Some(8),
                    "LC_ALL" => Some(9),
                    "LANG" => Some(10),
                    "LC_NUMERIC" => Some(11),
                    "TZDIR" => Some(12),
                    "IFS" => return Some(Cow::Borrowed(crate::word::DEFAULT_IFS)),
                    _ => None,
                };
                if let Some(i) = slot {
                    return self.inherited_scalars.get_or_init(Default::default)[i]
                        .get_or_init(|| std::env::var(name).ok())
                        .as_deref()
                        .map(Cow::Borrowed);
                }
            }
            Some(_) => {}
        }
        self.get(name).map(Cow::Owned)
    }

    // Listing or previewing a variable must not consume RANDOM, even through
    // a nameref subscript. Ordinary scalar paths can be borrowed for the stat.
    pub(crate) fn variable_is_directory(&self, name: &str) -> bool {
        self.dynamic
            .passive_lookup(|| {
                self.scalar_setting(name)
                    .is_some_and(|value| std::path::Path::new(value.as_ref()).is_dir())
            })
            .unwrap_or(false)
    }

    pub(crate) fn passive_lookup<T>(&self, read: impl FnOnce() -> T) -> Option<T> {
        self.dynamic.passive_lookup(read)
    }

    pub(crate) fn arithmetic_get(&self, name: &str) -> Result<Option<String>, &'static str> {
        if self.is_nameref(name)
            && let Cow::Owned(target) = self.reference_name(name)?
        {
            self.reference_value(name, &target)
        } else {
            Ok(self.get(name))
        }
    }

    fn reference_value(&self, name: &str, target: &str) -> Result<Option<String>, &'static str> {
        let depth = self.reference_depth.get();
        if depth >= 32 {
            return Err("array subscript nested too deeply");
        }
        self.reference_depth.set(depth + 1);
        let value = if !name.contains('[')
            && let Some((base, expr)) = array::subscript(target)
        {
            if self.is_associative(base) {
                crate::arithmetic::data_key(expr, &mut crate::arithmetic::ReadOnly(self))
                    .map(|key| self.assoc_value(base, &key).map(str::to_owned))
            } else {
                self.resolve_index(base, expr)
                    .map(|index| self.element(base, index))
            }
        } else {
            Ok(self.get(target))
        };
        self.reference_depth.set(depth);
        value
    }

    pub(crate) fn bad_read_subscript(&self, target: impl std::fmt::Display) {
        if self.dynamic.explicit_read() {
            diagnostic!("{target}: bad array subscript");
        }
    }

    fn expanding_prefix(&self, name: &str) -> bool {
        self.variables
            .get(name)
            .is_some_and(|v| v.origin == BindingOrigin::ExpandingPrefix)
    }

    fn live_pipeline_status(&self, name: &str) -> bool {
        name == "PIPESTATUS"
            && !self.pipe_status.substitution_prefix
            && !self.expanding_prefix(name)
    }

    pub(crate) fn mask_imported(&mut self, name: &str) {
        self.variables.insert(name.into(), Variable::default());
    }

    pub fn get(&self, name: &str) -> Option<String> {
        if name == "_" && !self.expanding_prefix(name) {
            return self
                .last_argument
                .clone()
                .or_else(|| std::env::var("_").ok())
                .or_else(|| std::env::args_os().next()?.into_string().ok());
        }
        if let Some(base) = name.strip_prefix(crate::word::ARRAY_INDEXES_PREFIX) {
            let resolved = self.reference_name(base).ok()?;
            let base = resolved.as_ref();
            let snapshot;
            let map = if self.live_table(base) {
                snapshot = self.table_snapshot(base);
                Some(&snapshot)
            } else {
                self.variables.get(base).and_then(Variable::associative)
            };
            if let Some(map) = map {
                return Some(map.ordered_keys().join("\0"));
            }
            let mut text = String::new();
            let mut decimal = itoa::Buffer::new();
            for index in self.indices(base) {
                if !text.is_empty() {
                    text.push('\0');
                }
                text.push_str(decimal.format(index));
            }
            return Some(text);
        }
        if let Cow::Owned(target) = self.reference_name(name).ok()? {
            return self.reference_value(name, &target).ok().flatten();
        }
        if let Some((base, index)) = array::subscript(name) {
            if self.is_associative(base) {
                return self.assoc_value(base, index).map(str::to_owned);
            }
            let i = self
                .resolve_read_index(base, index)
                .map_err(|error| {
                    if error == crate::session::SUBSCRIPT_RANGE {
                        self.bad_read_subscript(base);
                    }
                })
                .ok()?;
            return self.element(base, i);
        }
        if self.live_table(name) {
            return self.assoc_value(name, "0").map(str::to_owned);
        }
        if matches!(name, "BASHOPTS" | "SHELLOPTS") {
            return Some(self.option_list(name == "SHELLOPTS"));
        }
        if self.live_pipeline_status(name) || self.live_dirstack(name) {
            return self.element(name, 0);
        }
        if let Some(var) = self.variables.get(name).filter(|v| !v.dynamic) {
            return var
                .elements
                .as_ref()
                .map_or_else(|| var.value.clone(), |a| a.get(&0).map(str::to_owned));
        }
        if matches!(
            name,
            "BASH_SOURCE" | "BASH_LINENO" | "BASH_ARGC" | "BASH_ARGV" | "FUNCNAME" | "DIRSTACK"
        ) {
            return self.element(name, 0);
        }
        self.inherited_value(name)
    }

    fn inherited_non_utf8(name: &str) -> bool {
        matches!(std::env::var(name), Err(std::env::VarError::NotUnicode(_)))
    }

    fn inherited_value(&self, name: &str) -> Option<String> {
        if Self::listed_dynamic_text(name) && self.dynamic.withhold_implicit_read() {
            return None;
        }
        match name {
            "_" if !self.expanding_prefix("_") => self.get("_"),
            "BASH_EXECUTION_STRING" if self.execution_string.is_some() => {
                self.execution_string.as_deref().cloned()
            }
            "HISTCMD" | "BASH_MONOSECONDS" | "RANDOM" | "SECONDS" | "SRANDOM" => {
                self.dynamic_number(name).map(|v| v.to_string())
            }
            "COMP_WORDBREAKS" => Some(self.observe_text(
                "COMP_WORDBREAKS",
                self.word_breaks.clone().unwrap_or_else(|| {
                    crate::complete::default_word_breaks(self.shopt.hostcomplete).into()
                }),
            )),
            "BASHPID" => {
                let pid = std::process::id();
                self.dynamic.pid.set(Some(pid));
                Some(pid.to_string())
            }
            "BASH_SUBSHELL" => {
                let level = i64::from(self.subshell_depth).wrapping_add(self.subshell_offset);
                self.dynamic.depth.set(Some(level));
                Some(level.to_string())
            }
            "BASH_ARGV0" => Some(self.observe_text("BASH_ARGV0", self.arg0.clone())),
            "EPOCHSECONDS" | "EPOCHREALTIME" => {
                let dt = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()?;
                Some(if name == "EPOCHSECONDS" {
                    self.observe_text("EPOCHSECONDS", dt.as_secs().to_string())
                } else {
                    self.observe_text(
                        "EPOCHREALTIME",
                        format!(
                            "{}{}{:06}",
                            dt.as_secs(),
                            self.numeric_locale().decimal,
                            dt.subsec_micros()
                        ),
                    )
                })
            }
            "LINENO"
                if !self.fixed_lineno
                    && let Some(n) = self.assigned_lineno =>
            {
                Some(n.to_string())
            }
            "LINENO" => {
                let n = self.line();
                self.dynamic.lineno.set(Some(n as i64));
                Some(n.to_string())
            }
            "BASH_COMMAND" => self
                .current_command
                .as_ref()
                .map(|c| self.observe_text("BASH_COMMAND", c.text().to_owned())),
            "EUID" => Some(unsafe { libc::geteuid() }.to_string()),
            "UID" => Some(unsafe { libc::getuid() }.to_string()),
            "PPID" => Some(self.shell_pid.1.to_string()),
            "BASHOPTS" | "SHELLOPTS" => Some(self.option_list(name == "SHELLOPTS")),
            "BASH_VERSION" => Some(BASH_VERSION.into()),
            "GROUPS" | "BASH_VERSINFO" => self.element(name, 0),
            "SHELL" => std::env::var(name).ok().or_else(crate::word::account_shell),
            "TERM" => Some(std::env::var(name).unwrap_or_else(|_| "dumb".into())),
            "HOSTNAME" => std::env::var(name)
                .ok()
                .or_else(|| hostname().map(str::to_owned)),
            "PS4" => Some(std::env::var(name).unwrap_or_else(|_| "+ ".into())),
            "HOSTTYPE" => {
                Some(std::env::var(name).unwrap_or_else(|_| std::env::consts::ARCH.into()))
            }
            "OSTYPE" => Some(std::env::var(name).unwrap_or_else(|_| Self::os_type().into())),
            "MACHTYPE" => Some(Self::machine_type()),
            "BASH" => std::env::current_exe()
                .ok()?
                .into_os_string()
                .into_string()
                .ok(),
            "OPTIND" | "OPTERR" => Some("1".into()),
            "IFS" => Some(crate::word::DEFAULT_IFS.into()),
            "PATH" => Some(std::env::var(name).unwrap_or_else(|_| {
                "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".into()
            })),
            _ => match self.listed_environment.get() {
                Some(env) => env
                    .get(std::ffi::OsStr::new(name))?
                    .to_str()
                    .map(str::to_owned),
                None => std::env::var(name).ok(),
            },
        }
    }

    fn os_type() -> &'static str {
        if cfg!(target_os = "macos") {
            "darwin"
        } else {
            "linux-gnu"
        }
    }

    fn machine_type() -> String {
        let system = if cfg!(target_os = "macos") {
            "apple-darwin"
        } else if cfg!(target_env = "musl") {
            "unknown-linux-musl"
        } else {
            "unknown-linux-gnu"
        };
        format!("{}-{system}", std::env::consts::ARCH)
    }

    pub fn readonly(&self, name: &str) -> bool {
        let Ok(target) = self.reference_name(name) else {
            return true;
        };
        let base = array::subscript(&target).map_or(target.as_ref(), |(base, _)| base);
        Self::builtin_readonly(base) || self.variables.get(base).is_some_and(|var| var.readonly)
    }

    const BUILTIN_READONLY: [&str; 6] = [
        "BASHOPTS",
        "BASH_VERSINFO",
        "EUID",
        "PPID",
        "SHELLOPTS",
        "UID",
    ];

    fn builtin_readonly(name: &str) -> bool {
        Self::BUILTIN_READONLY.contains(&name)
    }

    pub(crate) fn adjusted_shell_level(level: i64, change: i64) -> i64 {
        let level = level.saturating_add(change);
        if level >= 1000 {
            diagnostic!("warning: shell level ({level}) too high, resetting to 1");
            1
        } else {
            level.max(0)
        }
    }

    pub fn initialize_shell_level(&mut self, env: &crate::startup::Environment) {
        let level = Self::adjusted_shell_level(env.shell_level, 1);
        self.variables.insert(
            "SHLVL".into(),
            Variable::scalar(Some(level.to_string()), true),
        );
    }

    pub fn assign(&mut self, name: &str, value: &str) {
        self.assign_value(name, Cow::Borrowed(value));
    }

    fn ordinary_assignment(name: &str) -> bool {
        !matches!(
            name,
            "BASH_ARGV0"
                | "BASHPID"
                | "BASH_SUBSHELL"
                | "LINENO"
                | "BASH_COMMAND"
                | "EPOCHSECONDS"
                | "EPOCHREALTIME"
                | "BASH_SOURCE"
                | "BASH_LINENO"
                | "BASH_ARGC"
                | "BASH_ARGV"
                | "DIRSTACK"
                | "IFS"
                | "HISTSIZE"
                | "HISTFILESIZE"
                | "OPTIND"
                | "PATH"
                | "PIPESTATUS"
        ) && !Self::time_locale_variable(name)
            && BindingSetting::named(name).is_none()
    }

    pub(crate) fn plain_prefix_operand(name: &str) -> bool {
        !matches!(name, "_" | "BASHOPTS" | "SHELLOPTS")
            && !Self::builtin_array_parameter(name)
            && Self::ordinary_assignment(name)
    }

    // Absence and an empty value both terminate recursive arithmetic lookup.
    // Actual expansion still distinguishes them for nounset and lazy branches.
    pub(crate) fn plain_arithmetic_leaf(value: Option<&str>) -> bool {
        value.is_none_or(|text| text.is_empty() || Self::plain_decimal(text).is_some())
    }

    pub(crate) fn plain_parent_operand(&self, name: &str, numeric: bool) -> bool {
        if let Some(var) = self.variables.get(name) {
            return !var.dynamic
                && !var.nameref
                && var.elements.is_none()
                && (!numeric || Self::plain_arithmetic_leaf(var.value.as_deref()));
        }
        !dynamic::is_dynamic(name)
            && !Self::listed_dynamic_text(name)
            && (!numeric || Self::plain_arithmetic_leaf(self.inherited_value(name).as_deref()))
    }

    pub(crate) fn capture_local(&self, name: &str) -> bool {
        self.capture_binding(name, false)
    }

    pub(crate) fn capture_binding(&self, name: &str, integer: bool) -> bool {
        name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            && !name.bytes().any(|b| b.is_ascii_uppercase())
            && self.plain_capture_binding(name, integer)
    }

    fn plain_capture_binding(&self, name: &str, integer: bool) -> bool {
        is_identifier(name)
            && !matches!(name, "histchars" | "auto_resume")
            && Self::ordinary_assignment(name)
            && self.variables.get(name).is_none_or(|v| {
                !v.readonly
                    && (integer || !v.integer)
                    && !v.dynamic
                    && !v.nameref
                    && v.elements.is_none()
                    && v.letter_case.is_none()
            })
    }

    pub(crate) fn discarded_printf_target(&self, target: &str) -> bool {
        let Some((name, index)) = array::subscript(target) else {
            // A simple output assignment has no subsequent observer in
            // this child. Uppercase user variables are equally discardable.
            return self.plain_capture_binding(target, false)
                && !Self::builtin_readonly(target)
                && !dynamic::is_dynamic(target)
                && !Self::listed_dynamic_text(target);
        };
        // A nonnegative literal index has no expansion or mutation to preserve.
        // Use the ordinary scalar guard so an attributed array still runs normally.
        Self::plain_decimal(index).is_some_and(|n| n >= 0) && self.capture_local(name)
    }

    pub(crate) fn plain_read_target(&self, name: &str) -> bool {
        is_identifier(name)
            && Self::ordinary_assignment(name)
            && !Self::builtin_readonly(name)
            && self.variables.get(name).map_or_else(
                || !dynamic::integer_attribute(name),
                |v| {
                    !v.nameref && !v.integer && !v.dynamic && v.elements.is_none()
                        // Case conversion can see the temporary IFS through a locale nameref.
                        && (v.letter_case.is_none()
                            || !CHARACTER_LOCALE_NAMES.iter().any(|name| self.is_nameref(name)))
                },
            )
    }

    pub(crate) fn can_append_scalar(&self, name: &str) -> bool {
        Self::ordinary_assignment(name)
            && !Self::builtin_readonly(name)
            && self.variables.get(name).is_some_and(|v| {
                !v.dynamic
                    && v.letter_case.is_none()
                    && !v.readonly
                    && !v.integer
                    && !v.nameref
                    && v.elements.is_none()
                    && v.value.is_some()
            })
    }

    // The caller checked integer and readonly attributes and resolved references.
    pub(crate) fn append_plain_scalar(&mut self, name: &str, suffix: &str) -> bool {
        if !Self::ordinary_assignment(name) {
            return false;
        }
        let Some(var) = self.variables.value_mut(name, self.allexport) else {
            return false;
        };
        if var.elements.is_some() || var.nameref || var.letter_case.is_some() || var.dynamic {
            return false;
        }
        var.append_scalar(suffix, self.allexport)
    }

    fn apply_variable_effects(&mut self, name: &str, value: &str) {
        match name {
            "IFS" => self.prefix_ifs = None,
            "HISTSIZE" | "HISTFILESIZE" => self.apply_history_limit(name, value),
            "OPTIND" => self.opt_offset = 0,
            "PATH" => self.hashes.clear(),
            _ => {}
        }
    }

    pub(crate) fn set_trace_fd(&mut self, value: &str, saved: Option<std::os::fd::RawFd>) {
        let next = if value.is_empty() {
            None
        } else if let Some(fd) = crate::execute::trace_descriptor(value) {
            Some(fd)
        } else {
            diagnostic!("BASH_XTRACEFD: {value}: invalid value for trace file descriptor");
            return;
        };
        self.switch_trace_fd(next, saved);
    }

    /// Applies one `BASH_XTRACEFD` assignment from a command prefix. Like GNU
    /// `xtrace_set`, a valid value leaves an intermediate prefix descriptor
    /// open. An empty value releases the current one, as `xtrace_reset` does.
    /// The caller's `outer` sink survives a temporary binding.
    pub(crate) fn step_prefix_trace_fd(&mut self, value: &str, outer: Option<std::os::fd::RawFd>) {
        if value.is_empty() {
            self.switch_trace_fd(None, outer);
        } else if let Some(fd) = crate::execute::trace_descriptor(value) {
            self.trace_fd = Some(fd);
        } else {
            diagnostic!("BASH_XTRACEFD: {value}: invalid value for trace file descriptor");
        }
    }

    pub(crate) fn release_temp_trace_fd(&mut self, saved: Option<std::os::fd::RawFd>) {
        if self.trace_fd != saved {
            self.switch_trace_fd(None, saved);
        }
    }

    pub(crate) fn reattach_trace_fd(&mut self, saved: Option<std::os::fd::RawFd>) {
        self.trace_fd = saved.filter(|&fd| crate::execute::usable_trace_fd(fd));
    }

    pub(crate) fn reattach_restored_trace_fd(&mut self, fd: std::os::fd::RawFd) {
        if self.trace_fd.is_none()
            && self
                .get("BASH_XTRACEFD")
                .as_deref()
                .and_then(crate::execute::trace_descriptor)
                == Some(fd)
        {
            self.trace_fd = Some(fd);
        }
    }

    pub(crate) fn release_replaced_trace_fd(&mut self, previous: std::os::fd::RawFd) {
        if self.trace_fd != Some(previous)
            && !self
                .locals
                .iter()
                .any(|scope| scope.trace_fd == Some(previous))
            && !crate::execute::fd::is_private(previous)
        {
            crate::execute::fd_replaced(self, previous, true);
            unsafe { libc::close(previous) };
        }
    }

    pub(crate) fn trace_fd_closed(&mut self, fd: std::os::fd::RawFd) {
        // Tracing follows the number across a dup or reopen. A permanent
        // close relinquishes it so a later reuse is independent.
        if self.trace_fd == Some(fd) {
            self.trace_fd = None;
        }
        for scope in &mut self.locals {
            if scope.trace_fd == Some(fd) {
                scope.trace_fd = None;
            }
        }
    }

    fn switch_trace_fd(
        &mut self,
        next: Option<std::os::fd::RawFd>,
        saved: Option<std::os::fd::RawFd>,
    ) {
        if self.trace_fd != next
            && let Some(previous) = std::mem::replace(&mut self.trace_fd, next)
            && saved != Some(previous)
            && !self
                .locals
                .iter()
                .any(|scope| scope.trace_fd == Some(previous))
            && !crate::execute::fd::is_private(previous)
        {
            // Bash transfers ownership of an explicitly selected descriptor.
            crate::execute::fd_replaced(self, previous, true);
            unsafe { libc::close(previous) };
        }
    }

    fn refresh_history_size(&mut self) {
        // A name reference can supply a variable, but restoring a scope must
        // never evaluate a subscript embedded in the reference.
        let target = if self.is_nameref("HISTSIZE") {
            self.scalar_reference_target("HISTSIZE")
        } else {
            Some("HISTSIZE")
        };
        let value = target.and_then(|name| self.element(name, 0));
        self.apply_history_limit("HISTSIZE", value.as_deref().unwrap_or(""));
    }

    fn refresh_binding_setting(&mut self, name: &str) {
        if Self::time_locale_variable(name) {
            self.refresh_time_locale(Some(name));
        }
        if name == "IFS" {
            self.prefix_ifs = None;
        }
        if let Some(setting) = BindingSetting::named(name) {
            setting.refresh(self, name);
        }
    }

    pub(crate) fn refresh_referenced_globignore(&mut self) {
        if let Some(mut previous) = self.referenced_globignore.take() {
            self.observe_globignore_reference(&mut previous);
            self.referenced_globignore = Some(previous);
        }
    }

    #[cold]
    fn observe_globignore_reference(&mut self, previous: &mut ReferencedGlobIgnore) {
        // Subscripts can reach a dynamic value through other arithmetic
        // variables or a nameref. Preserve the last explicit sample in that case.
        if let Some(value) = self.dynamic.passive_lookup(|| self.get("GLOBIGNORE"))
            && value != previous.value
        {
            self.shopt.glob.set_ignore(value.as_deref());
            previous.value = value;
        }
    }

    // A declaration initializer and a later assignment use the same live setter.
    fn assign_special_scalar(&mut self, name: &str, value: &str) -> bool {
        match name {
            "BASHPID" | "BASH_COMMAND" | "EPOCHSECONDS" | "EPOCHREALTIME" => return true,
            "LINENO" => {
                let n = crate::builtins::integer_operand(value).unwrap_or(0);
                self.assigned_lineno = Some(n);
                self.dynamic.lineno.set(Some(n));
                return true;
            }
            "BASH_SUBSHELL" => {
                let depth = crate::builtins::integer_operand(value).unwrap_or(0);
                self.subshell_offset = depth.wrapping_sub(i64::from(self.subshell_depth));
                return true;
            }
            "BASH_ARGV0" if !self.argv0_unset => self.arg0 = value.to_owned(),
            "COMP_WORDBREAKS" if !self.word_breaks_unset => {
                self.word_breaks = Some(value.to_owned())
            }
            _ if dynamic::is_dynamic(name) => self.set_dynamic(name, value),
            _ => {}
        }
        false
    }

    pub(crate) fn assign_value(&mut self, name: &str, mut value: Cow<'_, str>) {
        match self.reference_name(name) {
            Ok(Cow::Owned(_)) => {
                if let Err(e) = self.assign_target(name, &value) {
                    diagnostic!("{name}: {e}");
                }
                return;
            }
            Err(e) => {
                diagnostic!("{name}: {e}");
                return;
            }
            _ => {}
        }
        if self.is_nameref(name) && !Self::valid_reference_target(&value) {
            diagnostic!("{name}: invalid name reference");
            return;
        }
        if self.readonly(name) {
            return;
        }
        if self.store_expanding_prefix(name, None, &value) {
            return;
        }
        if self.live_table(name) {
            let _ = self.assign_key(name, "0".into(), value.into_owned());
            return;
        }
        if self.live_dirstack(name) || self.protected_array(name) {
            return;
        }
        let current = self.variables.get(name);
        let special = current.is_none_or(|v| v.dynamic || v.revive_dynamic);
        let mut letter_case = current.and_then(|v| v.letter_case);
        if current.is_some_and(|v| v.revive_dynamic) {
            let var = self.variables.value_mut(name, false).unwrap();
            var.mark_assigned();
            if name == "DIRSTACK" {
                *var.scalar_mut() = Some(String::new());
                return;
            }
            var.revive_dynamic = false;
            var.dynamic = true;
        }
        if special {
            if self.assign_special_scalar(name, &value) {
                return;
            }
            letter_case = self.variables.get(name).and_then(|v| v.letter_case);
        }
        let live = special
            && (dynamic::is_dynamic(name) || matches!(name, "BASH_ARGV0" | "COMP_WORDBREAKS"));
        if let Some(upper) = letter_case {
            value = Cow::Owned(self.convert_case(value.into_owned(), Some(upper)));
        }
        self.apply_variable_effects(name, &value);
        if let Some(var) = self.variables.value_mut(name, self.allexport) {
            if let Some(elements) = var.elements.as_mut().map(Rc::make_mut) {
                elements.insert(0, value.into_owned());
                var.array_assigned = true;
            } else if let (Some(current), Cow::Borrowed(text)) = (var.scalar_mut(), &value) {
                copy_text(current, text);
            } else {
                *var.scalar_mut() = Some(value.into_owned());
            }
            var.mark_assigned();
            var.exported |= self.allexport;
            self.refresh_binding_setting(name);
            return;
        }
        let exported = self.allexport || self.is_exported(name);
        // A new non-exported name already missed the process environment
        // in is_exported. An exported name may also be shell-only.
        let inherited = std::cell::OnceCell::new();
        if !exported {
            let _ = inherited.set(false);
        }
        self.variables.insert(
            name.into(),
            Variable {
                inherited,
                dynamic: live,
                integer: dynamic::integer_attribute(name),
                declared: true,
                value: Some(value.into_owned()),
                exported,
                ..Variable::default()
            },
        );
        self.refresh_binding_setting(name);
    }

    // An existing plain arithmetic variable can keep the decimal string's
    // capacity. Special variables retain their ordinary assignment hooks.
    pub(crate) fn write_scalar_decimal(
        &mut self,
        name: &str,
        value: i64,
    ) -> Option<Result<(), &'static str>> {
        self.update_decimal(name, |_| Some((value, ())))
    }

    pub(crate) fn step_decimal(&mut self, name: &str, delta: i64, postfix: bool) -> Option<i64> {
        if name == "_" {
            return None;
        }
        self.update_decimal(name, |text| {
            let old = Self::plain_decimal(text)?;
            let next = old.wrapping_add(delta);
            Some((next, if postfix { old } else { next }))
        })?
        .ok()
    }

    fn update_decimal<T>(
        &mut self,
        name: &str,
        update: impl FnOnce(&str) -> Option<(i64, T)>,
    ) -> Option<Result<T, &'static str>> {
        if !Self::ordinary_assignment(name) || Self::builtin_readonly(name) {
            return None;
        }
        let var = self.variables.value_mut(name, self.allexport)?;
        if var.dynamic || var.nameref || var.elements.is_some() {
            return None;
        }
        if var.readonly {
            return Some(Err(crate::session::READONLY));
        }
        let text = var.existing_scalar_mut()?;
        let (value, result) = update(text)?;
        copy_text(text, itoa::Buffer::new().format(value));
        var.mark_assigned();
        var.exported |= self.allexport;
        Some(Ok(result))
    }

    // An integer variable need not parse and reformat the same decimal.
    // Appending still depends on whether the target is an integer or text.
    pub(crate) fn assign_existing_number(&mut self, key: &str, n: i64) -> bool {
        if !key.ends_with('+')
            && let Some(result) = self.write_scalar_decimal(key, n)
        {
            return result.is_ok();
        }
        self.assign_existing_literal(key, itoa::Buffer::new().format(n))
    }

    // Only an existing scalar with ordinary assignment semantics can be
    // updated in place. A changed attribute takes effect on the very next write.
    pub(crate) fn assign_existing_literal(&mut self, key: &str, value: &str) -> bool {
        self.assign_existing_text(key, Cow::Borrowed(value))
    }

    pub(crate) fn assign_new_plain_literal(&mut self, name: &str, value: &str) -> bool {
        if name.ends_with('+')
            || self.allexport
            || !name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            || !Self::ordinary_assignment(name)
            || Self::builtin_readonly(name)
            || self.variables.contains_key(name)
            || std::env::var_os(name).is_some()
        {
            return false;
        }
        self.variables
            .insert(name.into(), Variable::scalar(Some(value.to_owned()), false));
        true
    }

    pub(crate) fn assign_existing_case(
        &mut self,
        dst: &str,
        src: &str,
        direction: crate::pattern::CaseDirection,
        all: bool,
    ) -> bool {
        use crate::pattern::CaseDirection;
        if self.allexport
            || is_collate_variable(dst)
            || !Self::ordinary_assignment(dst)
            || Self::builtin_readonly(dst)
            || !Self::plain_prefix_operand(src)
        {
            return false;
        }
        let locale = self.character_locale();
        let convert_slice = |buf: &mut String| {
            let end = if all {
                buf.len()
            } else {
                buf.chars().next().map_or(0, char::len_utf8)
            };
            let s = &mut buf[..end];
            match direction {
                CaseDirection::Upper => s.make_ascii_uppercase(),
                CaseDirection::Lower => s.make_ascii_lowercase(),
                CaseDirection::Toggle => {
                    // Only ASCII letters change, preserving every UTF-8 boundary.
                    for b in unsafe { s.as_bytes_mut() } {
                        if b.is_ascii_uppercase() {
                            *b = b.to_ascii_lowercase();
                        } else if b.is_ascii_lowercase() {
                            *b = b.to_ascii_uppercase();
                        }
                    }
                }
            }
        };
        if dst == src {
            let Some(var) = self.variables.value_mut(dst, false) else {
                return false;
            };
            if var.readonly
                || var.nameref
                || var.integer
                || var.dynamic
                || var.revive_dynamic
                || var.exported
                || var.elements.is_some()
                || var.letter_case.is_some()
            {
                return false;
            }
            let Some(buf) = var.value.as_mut() else {
                return false;
            };
            if locale != CharacterLocale::Ascii
                && (locale == CharacterLocale::Turkic || !buf.is_ascii())
            {
                return false;
            }
            convert_slice(buf);
            var.declared = true;
            return true;
        }
        let [Some(destination), Some(source)] = self.variables.entries.get_disjoint_mut([dst, src])
        else {
            return false;
        };
        if destination.readonly
            || destination.nameref
            || destination.integer
            || destination.dynamic
            || destination.revive_dynamic
            || destination.exported
            || destination.elements.is_some()
            || destination.letter_case.is_some()
            || source.dynamic
            || source.nameref
            || source.elements.is_some()
        {
            return false;
        }
        let Some(text) = source.value.as_deref() else {
            return false;
        };
        if locale != CharacterLocale::Ascii
            && (locale == CharacterLocale::Turkic || !text.is_ascii())
        {
            return false;
        }
        let buf = destination.value.get_or_insert_with(String::new);
        copy_text(buf, text);
        convert_slice(buf);
        destination.char_count.set(0);
        destination.declared = true;
        true
    }

    pub(crate) fn assign_existing_replace(
        &mut self,
        dst: &str,
        src: &str,
        needle: &str,
        replacement: &str,
        mode: crate::word::ReplaceMode,
    ) -> bool {
        if dst == src
            || needle.is_empty()
            || self.allexport
            || is_collate_variable(dst)
            || !Self::ordinary_assignment(dst)
            || Self::builtin_readonly(dst)
            || !Self::plain_prefix_operand(src)
        {
            return false;
        }
        let [Some(destination), Some(source)] = self.variables.entries.get_disjoint_mut([dst, src])
        else {
            return false;
        };
        if destination.readonly
            || destination.nameref
            || destination.integer
            || destination.dynamic
            || destination.revive_dynamic
            || destination.exported
            || destination.elements.is_some()
            || destination.letter_case.is_some()
            || source.dynamic
            || source.nameref
            || source.elements.is_some()
        {
            return false;
        }
        let Some(text) = source.value.as_deref() else {
            return false;
        };
        let buf = destination.value.get_or_insert_with(String::new);
        buf.clear();
        if !crate::word::literal_into(buf, text, needle, replacement, mode, false) {
            buf.push_str(text);
        }
        destination.char_count.set(0);
        destination.declared = true;
        true
    }

    pub(crate) fn assign_existing_text(&mut self, key: &str, value: Cow<'_, str>) -> bool {
        let (name, append) = key
            .strip_suffix('+')
            .map_or((key, false), |name| (name, true));
        if !Self::ordinary_assignment(name) || Self::builtin_readonly(name) {
            return false;
        }
        let Some(var) = self.variables.value_mut(name, self.allexport) else {
            return false;
        };
        if var.nameref {
            if append {
                return false;
            }
            // Copy the short resolved spelling before borrowing the destination
            // mutably. Longer and indexed references use normal assignment.
            let mut bytes = [0; 128];
            let Some(target) = self
                .scalar_reference_target(name)
                .filter(|s| s.len() <= bytes.len())
            else {
                return false;
            };
            let len = target.len();
            bytes[..len].copy_from_slice(target.as_bytes());
            return self.assign_existing_text(std::str::from_utf8(&bytes[..len]).unwrap(), value);
        }
        var.assign_existing(value, append, self.allexport)
    }

    // Both entries stay in the same table while the destination reuses its
    // allocation. Aliases and synthesized values take the usual lookup path.
    pub(crate) fn copy_existing_scalar(&mut self, dst: &str, src: &str) -> bool {
        if !Self::ordinary_assignment(dst) || Self::builtin_readonly(dst) {
            return false;
        }
        if let [digit @ b'1'..=b'9'] = src.as_bytes() {
            return self
                .positional
                .as_slice()
                .get(usize::from(digit - b'1'))
                .zip(self.variables.value_mut(dst, self.allexport))
                .is_some_and(|(value, var)| {
                    !var.nameref && var.assign_existing(Cow::Borrowed(value), false, self.allexport)
                });
        }
        if dst == src {
            // An empty append marks the ordinary scalar assigned and honors
            // allexport while preserving its bytes and cached character count.
            return Self::plain_prefix_operand(src)
                && self.can_append_scalar(dst)
                && self.append_plain_scalar(dst, "");
        }
        if !is_identifier(src) || !Self::plain_prefix_operand(src) {
            return false;
        }
        let [Some(destination), Some(src)] = self.variables.entries.get_disjoint_mut([dst, src])
        else {
            return false;
        };
        if src.dynamic || src.nameref || src.elements.is_some() || destination.nameref {
            return false;
        }
        let Some(value) = src.value.as_deref() else {
            return false;
        };
        let was_exported = destination.exported;
        if !destination.assign_existing(Cow::Borrowed(value), false, self.allexport) {
            return false;
        }
        let reached = self.allexport
            || Variables::reaches_child_with(&self.variables.inherited_names, dst, destination);
        if is_collate_variable(dst) {
            self.variables.collate_generation = next_collate_generation();
        }
        if reached {
            self.variables.env_generation = self.variables.env_generation.wrapping_add(1);
        }
        if self.allexport && !was_exported {
            self.variables.environment_names.take();
            VariablePrefix::invalidate_on_export(self.variables.prefix_names.get_mut(), dst);
        }
        true
    }

    pub(crate) fn remember_literal_argument(&mut self, words: &[String]) {
        self.remember_argument(words.last().map_or("", String::as_str));
    }

    pub(crate) fn remember_argument(&mut self, arg: &str) {
        if self.last_argument.as_deref() != Some(arg) {
            let slot = self.last_argument.get_or_insert_with(String::new);
            copy_text(slot, arg);
        }
    }

    pub(crate) fn completion_breaks(&self) -> Cow<'_, str> {
        let default = crate::complete::default_word_breaks(self.shopt.hostcomplete);
        if self.word_breaks_unset || !self.variables.contains_key("COMP_WORDBREAKS") {
            return Cow::Borrowed(self.word_breaks.as_deref().unwrap_or(default));
        }
        if let Some(value) = self.stored_scalar("COMP_WORDBREAKS") {
            return Cow::Borrowed(value);
        }
        self.get("COMP_WORDBREAKS")
            .map_or(Cow::Borrowed(default), Cow::Owned)
    }

    pub(crate) fn stored_scalar(&self, name: &str) -> Option<&str> {
        if name == "_" && !self.expanding_prefix(name) {
            return self.last_argument.as_deref();
        }
        if matches!(name, "BASHPID" | "BASHOPTS" | "SHELLOPTS" | "PIPESTATUS") {
            return None;
        }
        let Some(var) = self.variables.get(name) else {
            return (name == "BASH_EXECUTION_STRING")
                .then(|| self.execution_string.as_deref().map(String::as_str))
                .flatten();
        };
        if var.dynamic || var.nameref || var.elements.is_some() {
            return None;
        }
        var.value.as_deref()
    }

    // A scalar reference chain can be followed through borrowed table entries.
    // Indexed targets and virtual variables still use the general resolver.
    fn scalar_reference_target(&self, name: &str) -> Option<&str> {
        self.scalar_reference_target_if(name, |_| true)
    }

    pub(crate) fn scalar_reference_target_if(
        &self,
        name: &str,
        visible: impl Fn(&str) -> bool,
    ) -> Option<&str> {
        let mut target = self.variables.get(name)?.value.as_deref()?;
        for _ in 1..NAMEREF_LIMIT {
            if !is_identifier(target) {
                return None;
            }
            let Some(var) = self.variables.get(target).filter(|v| v.nameref) else {
                return Some(target);
            };
            if !visible(target) {
                return None;
            }
            target = var.value.as_deref()?;
        }
        None
    }

    pub(crate) fn referenced_scalar(&self, name: &str) -> Option<&str> {
        if self.is_nameref(name) {
            self.stored_scalar(self.scalar_reference_target(name)?)
        } else {
            self.stored_scalar(name)
        }
    }

    pub(crate) fn stored_or_unset_scalar(&self, name: &str) -> Option<Option<&str>> {
        if !Self::plain_prefix_operand(name) {
            return None;
        }
        if let Some(v) = self.referenced_scalar(name) {
            return Some(Some(v));
        }
        if let Some(var) = self.variables.get(name) {
            return (!var.dynamic && !var.nameref && var.elements.is_none())
                .then_some(var.value.as_deref());
        }
        if name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            && std::env::var_os(name).is_none()
        {
            return Some(None);
        }
        None
    }

    fn positional_index(name: &str) -> Option<usize> {
        if !name.as_bytes().first()?.is_ascii_digit() {
            return None;
        }
        name.parse::<usize>().ok()?.checked_sub(1)
    }

    pub(crate) fn positional_value(&self, name: &str) -> Option<&str> {
        let index = Self::positional_index(name)?;
        self.positional.as_slice().get(index).map(String::as_str)
    }

    pub(crate) fn positional_slice_count(&self, name: &str) -> Option<usize> {
        self.positional
            .char_count(Self::positional_index(name)?, true)
    }

    pub(crate) fn stored_char_count(&self, name: &str, follow_refs: bool) -> Option<usize> {
        if let Some(index) = Self::positional_index(name) {
            return self.positional.char_count(index, false);
        }
        let name = if follow_refs && self.is_nameref(name) {
            self.scalar_reference_target(name)?
        } else {
            name
        };
        if !is_identifier(name)
            || matches!(
                name,
                "_" | "BASHPID" | "BASHOPTS" | "SHELLOPTS" | "PIPESTATUS"
            )
        {
            return None;
        }
        let var = self.variables.get(name)?;
        if var.nameref || var.dynamic || var.elements.is_some() {
            return None;
        }
        let cached = var.char_count.get();
        if cached != 0 {
            return Some((cached - 1) as usize);
        }
        let length = crate::word::character_count(var.value.as_deref()?);
        if let Ok(n) = u32::try_from(length + 1) {
            var.char_count.set(n);
        }
        Some(length)
    }

    pub(crate) fn scalar_decimal(&self, name: &str) -> Option<i64> {
        Self::plain_decimal(self.stored_scalar(name)?)
    }

    pub(crate) fn plain_decimal(value: &str) -> Option<i64> {
        match value.as_bytes() {
            [b'0'] => Some(0),
            [b'1'..=b'9', ..] | [b'-', b'1'..=b'9', ..] => value.parse().ok(),
            _ => None,
        }
    }

    pub(crate) fn assignment_attributes(&self, name: &str) -> (bool, bool) {
        self.variables.get(name).map_or_else(
            || (dynamic::integer_attribute(name), false),
            |v| (v.integer, v.letter_case.is_some()),
        )
    }

    pub(crate) fn live_text_setter(&self, name: &str) -> bool {
        Self::listed_dynamic_text(name)
            && self
                .variables
                .get(name)
                .is_none_or(|v| v.dynamic || v.revive_dynamic)
    }

    pub fn integer(&self, name: &str) -> bool {
        self.variables
            .get(name)
            .map_or_else(|| dynamic::integer_attribute(name), |v| v.integer)
    }

    pub(crate) fn integer_value(
        &mut self,
        old: Option<&str>,
        expression: &str,
        append: bool,
    ) -> Result<String, &'static str> {
        let old = if append {
            crate::arithmetic::run(old.unwrap_or("0"), self)?
        } else {
            0
        };
        Ok(old
            .wrapping_add(crate::arithmetic::run(expression, self)?)
            .to_string())
    }

    pub(crate) fn is_exported(&self, name: &str) -> bool {
        self.variables.get(name).map_or_else(
            || {
                matches!(name, "PWD" | "OLDPWD")
                    || if self.variables.len() >= 32 || self.listed_environment.get().is_some() {
                        self.listed_environment()
                            .contains_key(std::ffi::OsStr::new(name))
                    } else {
                        std::env::var_os(name).is_some()
                    }
            },
            |var| var.exported,
        )
    }

    pub(crate) fn with_trap_signal(
        &mut self,
        number: i32,
        run: impl FnOnce(&mut Self) -> crate::Flow,
    ) -> crate::Flow {
        const NAME: &str = "BASH_TRAPSIG";
        let saved = self.variables.get(NAME).cloned();
        self.assign_value(NAME, Cow::Owned(number.to_string()));
        let result = run(self);
        if let Some(var) = saved {
            self.variables.insert(NAME.into(), var);
        } else {
            self.variables.remove(NAME);
        }
        result
    }

    pub fn save_variables(&self, names: &[&str]) -> Bindings {
        Bindings {
            variables: names
                .iter()
                .map(|&name| (name.into(), self.variables.get(name).cloned()))
                .collect(),
            opt_offset: names.contains(&"OPTIND").then_some(self.opt_offset),
            ..Bindings::default()
        }
    }

    // Special builtins retain their exported prefix bindings in POSIX mode.
    // Move the prepared strings and avoid snapshotting variables for restoration.
    pub fn persist_prefix(
        &mut self,
        assignments: &mut Vec<(String, String)>,
        evaluated_input: bool,
        preapplied_trace_fd: Option<Option<std::os::fd::RawFd>>,
    ) {
        // A redirected command applied the prefix sink before its redirections
        // and releases the caller's after undoing them.
        let outer_trace = self.trace_fd;
        let mut traced = false;
        for (name, value) in assignments.drain(..) {
            // A special builtin's environment persists in the nearest real
            // binding. A function prefix can itself hide another prefix.
            let function_prefix = self
                .variables
                .get(name.as_str())
                .is_some_and(|v| v.origin == BindingOrigin::CommandPrefix);
            if function_prefix && !evaluated_input {
                for scope in self.locals.iter_mut().rev() {
                    if let Some(previous) = scope.variables.remove(name.as_str()) {
                        self.env_scope_generation = self.env_scope_generation.wrapping_add(1);
                        if !previous
                            .as_ref()
                            .is_some_and(|v| v.origin == BindingOrigin::CommandPrefix)
                        {
                            break;
                        }
                    }
                }
            }
            let case = self
                .variables
                .get(name.as_str())
                .and_then(|v| v.letter_case);
            let value = self.convert_case(value, case);
            self.apply_variable_effects(&name, &value);
            if name == "BASH_XTRACEFD" {
                if preapplied_trace_fd.is_none() {
                    traced = true;
                    // The binding persists, so an empty value closes the
                    // caller's sink at once.
                    self.step_prefix_trace_fd(&value, None);
                }
            } else if let Some(setting) = BindingSetting::named(&name) {
                let array = self
                    .variables
                    .get(name.as_str())
                    .is_some_and(|v| v.elements.is_some());
                setting.apply(self, Some(&value), array);
            }
            if name == "BASH_ARGV0" && !self.argv0_unset {
                self.arg0.clone_from(&value);
            }
            let time_locale = Self::time_locale_variable(&name).then(|| name.clone());
            let var = self.variables.entry(name.into()).or_default();
            var.exported = true;
            var.mark_assigned();
            if !evaluated_input || !function_prefix {
                var.origin = BindingOrigin::Ordinary;
            }
            if let Some(array) = var.elements.as_mut() {
                Rc::make_mut(array).insert(0, value);
                var.array_assigned = true;
            } else {
                *var.scalar_mut() = Some(value);
            }
            if let Some(locale_name) = time_locale {
                self.refresh_time_locale(Some(&locale_name));
            }
        }
        // The persistent binding replaces the caller's global sink.
        if traced && let Some(previous) = outer_trace {
            self.release_replaced_trace_fd(previous);
        }
    }

    pub fn bind(&mut self, assignments: &[(String, String)]) -> Bindings {
        self.bind_variables(assignments, false, None)
    }

    pub(crate) fn bind_command(
        &mut self,
        assignments: &[(String, String)],
        arrays: &array::PrefixArrays,
        preapplied_trace_fd: Option<Option<std::os::fd::RawFd>>,
    ) -> Bindings {
        // Preparation checked each operand when it was encountered. A later
        // current-shell substitution can make the caller's binding readonly.
        // The already accepted prefix still shadows it for this command.
        let saved = self.bind_variables(assignments, true, preapplied_trace_fd);
        arrays.install(self);
        saved
    }

    fn command_variable(value: &str) -> Variable {
        Variable {
            origin: BindingOrigin::CommandPrefix,
            declared: true,
            value: Some(value.to_owned()),
            exported: true,
            ..Variable::default()
        }
    }

    // A single IFS prefix on read has no declaration scope or post-restore
    // hooks. Keep the previous binding directly, including for nested reads.
    pub(crate) fn bind_read_ifs(&mut self, value: &str) -> impl FnOnce(&mut Self) + use<> {
        let prefix = self.prefix_ifs.take();
        let prior = self
            .variables
            .replace_or_insert("IFS", Self::command_variable(value));
        move |session| {
            if prefix.is_some() {
                session.prefix_ifs = prefix;
            }
            session.restore_binding("IFS", prior);
        }
    }

    fn bind_variables(
        &mut self,
        assignments: &[(String, String)],
        prepared: bool,
        preapplied_trace_fd: Option<Option<std::os::fd::RawFd>>,
    ) -> Bindings {
        let mut saved = Bindings {
            variables: std::mem::take(&mut self.spare_bindings),
            ..Bindings::default()
        };
        for (name, value) in assignments {
            if !prepared && self.readonly(name) {
                continue;
            }
            if name == "POSIXLY_CORRECT" && saved.posix_settings.is_none() {
                saved.posix_settings = Some(PosixSettings {
                    expand_aliases: self.shopt.expand_aliases,
                    inherit_errexit: self.shopt.inherit_errexit,
                    interactive_comments: self.shopt.interactive_comments,
                    shift_verbose: self.shopt.shift_verbose,
                    sourcepath: self.shopt.sourcepath,
                });
            }
            if name == "OPTIND" {
                saved.opt_offset.get_or_insert(self.opt_offset);
            }
            if name == "IFS" && saved.prefix_ifs.is_none() {
                saved.prefix_ifs = self.prefix_ifs.take();
            }
            self.apply_variable_effects(name, value);
            if name == "BASH_XTRACEFD" {
                if !saved.variables.contains_key(name) {
                    saved.trace_fd = preapplied_trace_fd.unwrap_or(self.trace_fd);
                }
                if preapplied_trace_fd.is_none() {
                    self.step_prefix_trace_fd(value, saved.trace_fd);
                }
            } else if let Some(setting) = BindingSetting::named(name) {
                setting.apply(self, Some(value), false);
            }
            if Self::time_locale_variable(name) {
                // Only a selection that was put into effect is known to work.
                if saved.locale_order.iter().all(|k| k.is_empty()) {
                    saved.time_locale = self.effective_time_locale.clone();
                }
                saved.note_locale_variable(name);
            }
            let replacement = Self::command_variable(value);
            let original = self.variables.replace_or_insert(name.as_str(), replacement);
            if !saved.variables.contains_key(name.as_str()) {
                saved.variables.insert(name.clone(), original);
            }
            if Self::time_locale_variable(name) {
                self.refresh_time_locale(Some(name));
            }
        }
        saved
    }

    // Pending RHS operands can read and update these values before the command
    // starts. Installing them must not run PATH, HISTSIZE or option handlers.
    pub(crate) fn stage_prefix(
        &mut self,
        assignments: &[(String, String)],
        activate_locale: bool,
    ) -> Bindings {
        let mut saved = Bindings::default();
        for (name, value) in assignments {
            // RHS command substitutions inherit the caller's active locale.
            // Staged assignment words become effective when the builtin runs.
            // An inherited selection becomes effective only once validated.
            if Self::time_locale_variable(name) && self.effective_time_locale.is_none() {
                self.refresh_time_locale(None);
            }
            if activate_locale && Self::time_locale_variable(name) && saved.time_locale.is_none() {
                saved.time_locale = self.effective_time_locale.clone();
            }
            let previous = self.variables.insert(
                name.as_str().into(),
                Variable {
                    origin: BindingOrigin::ExpandingPrefix,
                    ..Variable::scalar(Some(value.clone()), true)
                },
            );
            saved.variables.entry(name.clone()).or_insert(previous);
            if activate_locale && Self::time_locale_variable(name) {
                self.refresh_time_locale(Some(name));
            }
        }
        saved
    }

    pub(crate) fn finish_staging(&mut self, saved: Bindings) {
        if let Some(locale) = saved.time_locale {
            self.effective_time_locale = Some(locale);
        }
        for (name, previous) in saved.variables {
            self.restore_binding(&name, previous);
        }
    }

    // A substitution executes shell commands with the staged variables. Its
    // own assignments use the ordinary command-prefix rules.
    pub(crate) fn prefix_substitution<T>(
        &mut self,
        saved: Option<&Bindings>,
        run: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let Some(saved) = saved else { return run(self) };
        let path_name = if saved.variables.contains_key("PATH") {
            Some("PATH")
        } else if self.is_nameref("PATH") {
            self.scalar_reference_target("PATH")
                .filter(|n| saved.variables.contains_key(*n))
        } else {
            None
        };
        // Keep inherited entries inspectable while the first simple command
        // searches the temporary PATH. A nested function is one such command.
        let pending = path_name.map(|name| {
            Box::new(SubstitutionPath {
                name: name.into(),
                previous: saved.variables[name].clone(),
            })
        });
        let parent_path = self.substitution_path;
        let parent_pending = pending.map(|path| {
            self.substitution_path = true;
            if let Some(var) = self.variables.get_mut(path.name.as_str()) {
                var.substitution_path_binding = true;
            }
            self.pending_path.replace(path)
        });
        let parent_argument = saved.variables.contains_key("_").then(|| {
            let staged = self.get("_");
            std::mem::replace(&mut self.last_argument, staged)
        });
        let parent_status = self.pipe_status.substitution_prefix;
        self.pipe_status.substitution_prefix |= saved.variables.contains_key("PIPESTATUS");
        for (name, previous) in &saved.variables {
            let depth = match previous {
                Some(v) if v.visible_in(NameList::Assigned) => v.name_depth,
                Some(_) => self.function_depth + 1,
                None if self.inherited_assigned_name(name) => 0,
                None => self.function_depth + 1,
            };
            if let Some(var) = self.variables.get_mut(name.as_str()) {
                var.origin = BindingOrigin::CommandPrefix;
                var.name_depth = depth;
            }
        }
        let result = run(self);
        for name in saved.variables.keys() {
            if let Some(var) = self.variables.get_mut(name.as_str()) {
                var.origin = BindingOrigin::ExpandingPrefix;
                var.name_depth = 0;
                var.substitution_path_binding = false;
            }
        }
        if let Some(pending) = parent_pending {
            self.pending_path = pending;
        }
        self.substitution_path = parent_path;
        self.pipe_status.substitution_prefix = parent_status;
        if let Some(arg) = parent_argument {
            self.last_argument = arg;
        }
        result
    }

    // GNU disposes the temporary environment after execute_simple_command
    // returns, including a simple pipeline stage launched by the parent.
    pub(crate) fn with_substitution_path<T>(
        &mut self,
        simple: bool,
        command: impl FnOnce(&mut Self) -> T,
    ) -> T {
        let path = if simple {
            self.pending_path.take()
        } else {
            None
        };
        let result = command(self);
        self.finish_substitution_path(path);
        result
    }

    pub(crate) fn finish_substitution_path(&mut self, path: Option<Box<SubstitutionPath>>) {
        let Some(path) = path else { return };
        self.substitution_path = false;
        if path.name == "PATH" {
            self.hashes.clear();
        }
        if self
            .variables
            .get(path.name.as_str())
            .is_none_or(|v| !v.declared || v.substitution_path_binding)
        {
            self.restore_binding(&path.name, path.previous);
        }
    }

    pub(crate) fn exchange_prefix(&mut self, saved: &mut Bindings) {
        for (key, other) in &mut saved.variables {
            let current = self.variables.remove(key.as_str());
            if let Some(value) = std::mem::replace(other, current) {
                self.variables.insert(key.as_str().into(), value);
            }
        }
    }

    pub fn restore(&mut self, mut bindings: Bindings) {
        if bindings.prefix_ifs.is_some() {
            self.prefix_ifs = bindings.prefix_ifs;
        }
        if let Some(offset) = bindings.opt_offset {
            self.opt_offset = offset;
        }
        // GNU restores locale variables one at a time. Keep the values the
        // command saw so each step can be replayed.
        let restored = LOCALE_KEYS.map(|key| bindings.variables.contains_key(key));
        // Only a restored variable changes value, so only its value is kept.
        let during = restored.contains(&true).then(|| {
            let mut during = [None, None, None];
            for (i, key) in LOCALE_KEYS.into_iter().enumerate() {
                if restored[i] {
                    // The common values need no allocation.
                    during[i] = self.locale_setting(key).map(|v| match v.as_ref() {
                        "" => Cow::Borrowed(""),
                        "C" => Cow::Borrowed("C"),
                        "POSIX" => Cow::Borrowed("POSIX"),
                        _ => Cow::Owned(v.into_owned()),
                    });
                }
            }
            during
        });
        // Restore the entire scope before resolving a setting. Its nameref
        // target can be another local in this same frame.
        let mut changed = Vec::new();
        for (name, original) in bindings.variables.drain() {
            self.restore_binding(&name, original);
            // Only queue names with a post-restore hook. In particular,
            // IFS and locale variables are already handled separately.
            if BindingSetting::named(&name).is_some()
                || matches!(name.as_str(), "HISTSIZE" | "HISTFILESIZE" | "PATH")
            {
                changed.push(name);
            }
        }
        if bindings.variables.capacity() <= 16 && self.spare_bindings.capacity() == 0 {
            self.spare_bindings = std::mem::take(&mut bindings.variables);
        }
        if let Some(during) = during {
            self.restore_time_locale(
                during,
                restored,
                bindings.time_locale.take(),
                bindings.locale_order,
            );
        }
        // Both spellings of IGNOREEOF can leave scope together.
        changed.sort_unstable();
        for name in changed {
            if name == "BASH_XTRACEFD" {
                let target = bindings
                    .trace_fd
                    .filter(|&fd| crate::execute::usable_trace_fd(fd));
                self.switch_trace_fd(target, None);
                continue;
            }
            if let Some(setting) = BindingSetting::named(&name) {
                setting.refresh(self, &name);
                if let BindingSetting::Posix = setting
                    && let Some(old) = bindings.posix_settings
                {
                    self.shopt.expand_aliases = old.expand_aliases;
                    self.shopt.inherit_errexit = old.inherit_errexit;
                    self.shopt.interactive_comments = old.interactive_comments;
                    self.shopt.shift_verbose = old.shift_verbose;
                    self.shopt.sourcepath = old.sourcepath;
                }
                continue;
            }
            if name == "HISTSIZE" {
                self.refresh_history_size();
            } else if name == "HISTFILESIZE" {
                let value = self
                    .variables
                    .get(name.as_str())
                    .map_or_else(|| std::env::var(&name).ok(), |v| v.value.clone());
                self.apply_history_limit(&name, value.as_deref().unwrap_or(""));
            }
            if name == "PATH" {
                self.hashes.clear();
            }
        }
    }

    fn reveal_output_binding(&mut self, name: &str, bindings: &mut Bindings) {
        if !bindings.variables.is_empty() {
            let base = array::subscript(name).map_or(name, |(base, _)| base);
            if let Some((name, previous)) = bindings.variables.remove_entry(base) {
                self.restore_binding(&name, previous);
            }
        }
    }

    fn restore_binding(&mut self, name: &str, original: Option<Variable>) {
        if let Some(var) = original {
            self.variables.replace_or_insert(name, var);
        } else {
            self.variables.remove(name);
        }
    }

    pub(crate) const DYNAMIC_ENV_NAMES: [&'static str; 6] = [
        "BASHOPTS",
        "SHELLOPTS",
        "BASHPID",
        "BASH_ARGV0",
        "BASH_SUBSHELL",
        "LINENO",
    ];

    // Sampling exported dynamic variables can also update the values shown
    // by set. Keep those reads in the substitution shell, including outer
    // exported bindings shadowed by a local.
    pub(crate) fn has_dynamic_exports(&self) -> bool {
        Self::DYNAMIC_ENV_NAMES.iter().any(|&name| {
            self.variables.get(name).is_some_and(|v| v.exported)
                || self.locals.iter().any(|scope| {
                    scope
                        .variables
                        .get(name)
                        .and_then(Option::as_ref)
                        .is_some_and(|v| v.exported)
                })
        })
    }

    // Preserve arbitrary inherited environment bytes. Only shell-authored
    // changes and command-prefix assignments use the UTF-8 language model.
    pub fn environment_changes<'a>(
        &'a self,
        assignments: &'a [(String, String)],
    ) -> impl Iterator<Item = (&'a str, Option<Cow<'a, str>>)> {
        // Exported bindings from outer function scopes are still visible to a
        // child when an inner local has no exported value. Apply the scopes in
        // order so the nearest exported value (or command prefix) wins.
        let change = |name: &'a str, var: &'a Variable, outer: &[Bindings]| {
            if var.exported && var.elements.is_none() && var.value.is_some() {
                let value = match name {
                    "BASHOPTS" | "SHELLOPTS" => {
                        Some(Cow::Owned(self.option_list(name == "SHELLOPTS")))
                    }
                    "BASHPID" | "BASH_ARGV0" | "BASH_SUBSHELL" | "LINENO" if var.dynamic => {
                        self.inherited_value(name).map(Cow::Owned)
                    }
                    _ => var.value.as_deref().map(Cow::Borrowed),
                };
                Some((name, value))
            } else if var.exports_inherited_bytes() {
                None
            } else if var.exported && var.elements.is_some() && var.array_assigned
                || var.inherited(name) && !outer.iter().any(|s| s.variables.contains_key(name))
            {
                Some((name, None))
            } else {
                None
            }
        };
        self.locals
            .iter()
            .enumerate()
            .flat_map(move |(i, scope)| {
                scope.variables.iter().filter_map(move |(name, var)| {
                    let entry = change(name, var.as_ref()?, &self.locals[..i])?;
                    // An exported local -I can restore the process value
                    // even when an outer binding masks it.
                    if self
                        .inherited_bytes_locals
                        .as_ref()
                        .is_some_and(|names| names.contains_key(name))
                        && self.locals[i + 1..]
                            .iter()
                            .filter_map(|s| s.variables.get(name)?.as_ref())
                            .chain(self.variables.get(name.as_str()))
                            .any(Variable::exports_inherited_bytes)
                    {
                        return None;
                    }
                    Some(entry)
                })
            })
            .chain(
                self.variables
                    .environment_entries()
                    .filter_map(move |(name, var)| change(name, var, &self.locals)),
            )
            .chain(self.function_environment.values().map(|export| {
                (
                    export.key.as_str(),
                    export.body.as_deref().map(Cow::Borrowed),
                )
            }))
            .chain(
                assignments
                    .iter()
                    .map(|(k, v)| (k.as_str(), Some(Cow::Borrowed(v.as_str())))),
            )
    }

    pub fn search_path<'a>(
        &'a self,
        assignments: &'a [(String, String)],
    ) -> Cow<'a, std::ffi::OsStr> {
        if let Some((_, path)) = assignments.iter().rev().find(|(k, _)| k == "PATH") {
            return Cow::Borrowed(path.as_ref());
        }
        if let Some(var) = self.variables.get("PATH") {
            if var.nameref {
                let Some(target) = self.scalar_reference_target("PATH") else {
                    return Cow::Borrowed("".as_ref());
                };
                if let Some(value) = self.variables.get(target) {
                    return Cow::Borrowed(value.value.as_deref().unwrap_or("").as_ref());
                }
                return Cow::Owned(std::env::var_os(target).unwrap_or_default());
            }
            return Cow::Borrowed(var.value.as_deref().unwrap_or("").as_ref());
        }
        self.inherited_path
            .get_or_init(|| {
                std::env::var_os("PATH")
                    .unwrap_or_else(|| self.get("PATH").unwrap_or_default().into())
            })
            .as_os_str()
            .into()
    }

    pub fn line(&self) -> usize {
        self.signal_line
            .unwrap_or_else(|| self.current_command.as_ref().map_or(1, |c| c.line()))
    }

    pub(crate) fn declaration_inherits_type(
        &self,
        name: &str,
        command: &str,
        options: &[String],
    ) -> bool {
        let flags = || options.iter();
        if flags().any(|arg| arg.starts_with('-') && arg.contains('A')) {
            return true;
        }
        if flags().any(|arg| arg.starts_with('-') && arg.contains('a')) {
            return false;
        }
        if self.function_depth != 0
            && matches!(command, "local" | "declare" | "typeset")
            && !self.shopt.localvar_inherit
            && !flags().any(|arg| arg.starts_with('-') && arg.contains(['I', 'g']))
            && self
                .declaration_scope(name)
                .is_some_and(|index| !self.locals[index].variables.contains_key(name))
        {
            return false;
        }
        self.is_associative(name)
    }

    fn declaration_scope(&self, name: &str) -> Option<usize> {
        if self.function_depth == 0 {
            return None;
        }
        self.locals
            .iter()
            .rposition(|scope| !scope.temporary || scope.variables.contains_key(name))
    }

    pub fn enter_scope(&mut self, bindings: &mut Bindings, temporary: bool) {
        let mut scope = std::mem::take(bindings);
        scope.temporary = temporary;
        self.locals.push(scope);
        self.bump_env_scope();
    }

    pub fn leave_scope(&mut self) {
        let scope = self.locals.pop().expect("variable scope");
        if let Some(names) = &mut self.inherited_bytes_locals {
            names.retain(|_, index| *index < self.locals.len());
            if names.is_empty() {
                self.inherited_bytes_locals = None;
            }
        }
        self.bump_env_scope();
        if self.locals.is_empty() && self.locals.capacity() > 512 {
            self.locals.shrink_to(8);
        }
        let saved_options = scope.set_options;
        self.restore(scope);
        if let Some(bits) = saved_options {
            self.restore_set_options(bits);
        }
    }

    pub(crate) fn pop_call_site(&mut self) {
        self.call_lines.pop();
        self.function_names.pop();
        self.source_names.pop();
        // A script can keep its synthetic main frame until exit. Trim once
        // after a deep call chain, preserving space for ordinary nested calls.
        if self.function_names.len() <= 1 && self.function_names.capacity() > 512 {
            self.call_lines.shrink_to(8);
            self.function_names.shrink_to(8);
            self.source_names.shrink_to(8);
            self.debug_args.shrink_to(8);
        }
    }

    pub fn enter_function(&mut self, bindings: &mut Bindings) {
        self.enter_scope(bindings, false);
        self.function_depth += 1;
    }

    pub(crate) fn local_reply(&mut self, last: u8) {
        if self.shopt.localvar_inherit
            || self.variables.contains_key("REPLY")
            || std::env::var_os("REPLY").is_some()
        {
            self.declare(
                "local",
                &["REPLY".into()],
                None,
                last,
                &mut Bindings::default(),
            );
        } else {
            self.locals
                .iter_mut()
                .rev()
                .find(|scope| !scope.temporary)
                .expect("function scope")
                .variables
                .insert("REPLY".into(), None);
            self.variables.insert("REPLY".into(), Variable::default());
        }
    }

    pub fn leave_function(&mut self) {
        self.leave_scope();
        self.function_depth -= 1;
    }
}

pub(crate) fn hostname() -> Option<&'static str> {
    static NAME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let mut bytes = [0u8; 256];
        if unsafe { libc::gethostname(bytes.as_mut_ptr().cast(), bytes.len() - 1) } != 0 {
            return None;
        }
        let end = memchr::memchr(0, &bytes).unwrap_or(bytes.len());
        Some(String::from_utf8_lossy(&bytes[..end]).into_owned())
    })
    .as_deref()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deleting_all_matches_does_not_reserve_the_subject_length() {
        let mut shell = Session::default();
        shell.assign("src", &"0".repeat(1024 * 1024));
        shell.assign("dst", "");
        assert!(shell.assign_existing_replace(
            "dst",
            "src",
            "0",
            "",
            crate::word::ReplaceMode::All
        ));
        let dst = shell.variables.get("dst").unwrap().value.as_ref().unwrap();
        assert!(dst.is_empty());
        assert!(dst.capacity() < 8192);
        shell.assign("src", &("a".repeat(65536) + "0"));
        assert!(shell.assign_existing_replace(
            "dst",
            "src",
            "0",
            "",
            crate::word::ReplaceMode::All
        ));
        assert_eq!(shell.stored_scalar("dst").unwrap(), "a".repeat(65536));
    }

    #[test]
    fn sparse_environment_index_balances_key_copies_and_private_table_scans() {
        let mut vars = Variables::default();
        let long = "QA_EXPORTED_".repeat(1800);
        vars.insert(
            long.as_str().into(),
            Variable::scalar(Some("ok".into()), true),
        );
        for i in 0..64 {
            vars.insert(format!("qa_private_{i}").into(), Variable::default());
        }
        assert!(
            vars.environment_entries()
                .any(|(name, v)| name == long && v.exported)
        );
        assert!(vars.environment_names.get().unwrap().is_none());
        for i in 64..1024 {
            vars.insert(format!("qa_private_{i}").into(), Variable::default());
        }
        assert_eq!(
            vars.environment_entries()
                .filter(|(_, v)| v.exported)
                .count(),
            1
        );
        assert!(vars.environment_names.get().unwrap().is_some());
    }

    #[test]
    fn sparse_child_names_survive_temporary_bindings_and_rebuild_after_bulk_exports() {
        let mut vars = Variables::default();
        for i in 0..256 {
            vars.insert(format!("qa_private_{i}").into(), Variable::default());
        }
        let name = "qa_private_17";
        let selected = |vars: &Variables| {
            vars.environment_entries()
                .filter(|(_, v)| v.exported)
                .map(|(n, _)| n.to_owned())
                .collect::<Vec<_>>()
        };
        assert!(selected(&vars).is_empty());
        let original = vars
            .environment_names
            .get()
            .unwrap()
            .as_ref()
            .unwrap()
            .stable
            .clone();
        for _ in 0..12 {
            let old = vars
                .insert(name.into(), Variable::scalar(Some("prefix".into()), true))
                .unwrap();
            assert_eq!(selected(&vars), [name]);
            vars.insert(name.into(), old);
            assert!(selected(&vars).is_empty());
            assert!(Rc::ptr_eq(
                &original,
                &vars
                    .environment_names
                    .get()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .stable
            ));
        }
        for i in 0..12 {
            vars.insert(
                format!("qa_export_{i}").into(),
                Variable::scalar(Some("v".into()), true),
            );
        }
        assert!(vars.environment_names.get().is_none());
        assert_eq!(selected(&vars).len(), 12);
        vars.remove("qa_export_0");
        assert_eq!(selected(&vars).len(), 11);
    }

    #[test]
    fn export_prefix_drops_private_matches_after_listing_all_names() {
        let mut vars = Variables::default();
        for i in 0..64 {
            vars.insert(
                format!("qa{i}_{}", "x".repeat(1024)).into(),
                Variable::scalar(Some("v".into()), false),
            );
        }
        vars.insert(
            "qa_visible".into(),
            Variable::scalar(Some("v".into()), true),
        );
        let mut names = Vec::new();
        vars.append_visible("qa", NameList::Assigned, &mut names);
        assert_eq!(names.len(), 65);
        names.clear();
        vars.append_visible("qa", NameList::Exported, &mut names);
        assert_eq!(names, ["qa_visible"]);
        assert_eq!(vars.prefix_names.borrow().as_ref().unwrap().keys.len(), 1);
        names.clear();
        vars.append_visible("qa", NameList::Assigned, &mut names);
        assert_eq!(names.len(), 65);
    }

    #[test]
    fn narrowing_all_names_preserves_a_small_set_across_listing_modes() {
        let mut vars = Variables::default();
        for i in 0..64 {
            vars.insert(
                format!("qa{i}_{}", "x".repeat(1024)).into(),
                Variable::scalar(Some("v".into()), false),
            );
        }
        vars.insert(
            "qa_keep_private".into(),
            Variable::scalar(Some("v".into()), false),
        );
        vars.insert(
            "qa_keep_public".into(),
            Variable::scalar(Some("v".into()), true),
        );
        let mut names = Vec::new();
        vars.append_visible("qa", NameList::Assigned, &mut names);
        names.clear();
        vars.append_visible("qa_keep", NameList::Assigned, &mut names);
        assert_eq!(names.len(), 2);
        names.clear();
        vars.append_visible("qa_keep", NameList::Exported, &mut names);
        assert_eq!(names, ["qa_keep_public"]);
        assert_eq!(vars.prefix_names.borrow().as_ref().unwrap().keys.len(), 2);
    }

    #[test]
    fn variable_prefix_misses_respect_long_name_insert_and_remove() {
        let mut vars = Variables::default();
        for i in 0..4096 {
            vars.insert(
                format!("v{i}").into(),
                Variable {
                    declared: true,
                    ..Default::default()
                },
            );
        }
        let mut names = Vec::new();
        vars.append_visible("v", NameList::Declared, &mut names);
        assert_eq!(names.len(), 4096);
        names.clear();
        vars.append_visible("v4095", NameList::Declared, &mut names);
        assert_eq!(names, ["v4095"]);
        assert!(vars.prefix_names.borrow().as_ref().unwrap().keys.capacity() < 32);
        let huge = "v".repeat(65537);
        vars.append_visible(&huge, NameList::Declared, &mut Vec::new());
        let sibling = format!("{huge}x");
        vars.insert(
            sibling.as_str().into(),
            Variable {
                declared: true,
                ..Default::default()
            },
        );
        let mut names = Vec::new();
        vars.append_visible(&format!("{huge}a"), NameList::Declared, &mut names);
        assert!(names.is_empty());
        vars.append_visible(&sibling, NameList::Declared, &mut names);
        assert_eq!(names, [sibling.as_str()]);
        vars.remove(&sibling);
        vars.insert(
            huge.as_str().into(),
            Variable {
                declared: true,
                ..Default::default()
            },
        );
        let mut names = Vec::new();
        vars.append_visible(&huge, NameList::Declared, &mut names);
        assert_eq!(names, [huge.as_str()]);
        vars.remove(&huge);
        let mut names = Vec::new();
        vars.append_visible(&huge, NameList::Declared, &mut names);
        assert!(names.is_empty());
    }

    #[test]
    fn removing_shell_only_names_releases_their_bindings_and_export_changes() {
        let mut session = Session::default();
        let code = r#"
            for ((i=0; i<64; i++)); do
                name=tonari_qa_tmp_$i
                printf -v "$name" %s value
                unset -v "$name"
                eval "$name () { :; }"
                export -f "$name"
                unset -f "$name"
            done
        "#;
        assert_eq!(
            crate::input::text(&mut session, code, 0, false, false, None),
            crate::Flow::Continue(0)
        );
        assert!(
            !session
                .variables
                .keys()
                .any(|n| n.starts_with("tonari_qa_tmp_"))
        );
        assert!(session.function_environment.is_empty());
    }

    #[test]
    fn function_locals_and_command_prefixes_restore_nested_shell_values() {
        let key = "TONARI_TEST_SCOPE";
        let mut session = Session::default();
        session.assign(key, "global");
        session.enter_function(&mut Default::default());
        assert_eq!(
            session.declare(
                "local",
                &[format!("{key}=local")],
                None,
                0,
                &mut Default::default()
            ),
            crate::Flow::Continue(0)
        );
        let prefix = session.bind(&[(key.into(), "temporary".into())]);
        assert_eq!(session.get(key).as_deref(), Some("temporary"));
        assert!(session.is_exported(key));
        session.restore(prefix);
        assert_eq!(session.get(key).as_deref(), Some("local"));
        session.leave_function();
        assert_eq!(session.get(key).as_deref(), Some("global"));
    }
}
