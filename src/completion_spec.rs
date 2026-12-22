use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::path::Path;
use std::rc::Rc;

use crate::{Session, complete, execute, parser, pattern};

const FIXED_NAME_MAX: usize = 32;

pub(crate) const KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "case", "esac", "for", "select", "while", "until", "do",
    "done", "in", "function", "time", "{", "}", "!", "[[", "]]", "coproc",
];
macro_rules! actions {
    (
        generation_order: [$($ordered:ident),+ $(,)?],
        $( $kind:ident => ($name:literal, $flag:literal $(, $short:literal)?) ),+ $(,)?
    ) => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum CompAction { $( $ordered ),+ }
        impl CompAction {
            const GENERATION_ORDER: &[Self] = &[$(Self::$ordered),+];
            const DISPLAY_ORDER: &[Self] = &[$(Self::$kind),+];
            fn flag(self) -> &'static str {
                match self { $(Self::$kind => $flag),+ }
            }
            fn parse(name: &str) -> Option<Self> {
                match name { $($name => Some(Self::$kind),)+ _ => None }
            }
            fn short(flag: char) -> Option<Self> {
                match flag { $($( $short => Some(Self::$kind), )?)+ _ => None }
            }
        }
    }
}

// GNU generates action groups in a different order from the flags in complete -p.
actions! {
    generation_order: [
        Alias, Arrayvar, Binding, Builtin, Disabled, Enabled, Export, Function, Helptopic,
        Hostname, Job, Keyword, Running, Setopt, Shopt, Signal, Stopped, Variable, Command,
        File, User, Group, Service, Directory,
    ],
    Alias => ("alias", "-a", 'a'),
    Builtin => ("builtin", "-b", 'b'),
    Command => ("command", "-c", 'c'),
    Directory => ("directory", "-d", 'd'),
    Export => ("export", "-e", 'e'),
    File => ("file", "-f", 'f'),
    Group => ("group", "-g", 'g'),
    Job => ("job", "-j", 'j'),
    Keyword => ("keyword", "-k", 'k'),
    Service => ("service", "-s", 's'),
    User => ("user", "-u", 'u'),
    Variable => ("variable", "-v", 'v'),
    Arrayvar => ("arrayvar", "-A arrayvar"),
    Binding => ("binding", "-A binding"),
    Disabled => ("disabled", "-A disabled"),
    Enabled => ("enabled", "-A enabled"),
    Function => ("function", "-A function"),
    Helptopic => ("helptopic", "-A helptopic"),
    Hostname => ("hostname", "-A hostname"),
    Running => ("running", "-A running"),
    Setopt => ("setopt", "-A setopt"),
    Shopt => ("shopt", "-A shopt"),
    Signal => ("signal", "-A signal"),
    Stopped => ("stopped", "-A stopped"),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct CompActions(u32);

const _: () = assert!(CompAction::GENERATION_ORDER.len() <= u32::BITS as usize);

impl CompAction {
    const fn bit(self) -> u32 {
        1 << self as u8
    }
}

impl CompActions {
    fn insert(&mut self, action: CompAction) {
        self.0 |= action.bit();
    }

    fn only(self, action: CompAction) -> bool {
        self.0 == action.bit()
    }

    fn contains(self, action: CompAction) -> bool {
        self.0 & action.bit() != 0
    }

    fn iter(self) -> impl Iterator<Item = CompAction> {
        let mut bits = self.0;
        std::iter::from_fn(move || {
            if bits == 0 {
                return None;
            }
            let i = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            Some(CompAction::GENERATION_ORDER[i])
        })
    }
}

macro_rules! options {
    ($( $kind:ident => $name:literal ),+ $(,)?) => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum CompOption { $( $kind ),+ }
        impl CompOption {
            const ALL: &[Self] = &[$(Self::$kind),+];
            fn parse(name: &str) -> Option<Self> {
                match name { $($name => Some(Self::$kind),)+ _ => None }
            }
            fn name(self) -> &'static str { match self { $(Self::$kind => $name),+ } }
        }
    }
}

options! {
    Bashdefault => "bashdefault",
    Default => "default",
    Dirnames => "dirnames",
    Filenames => "filenames",
    Fullquote => "fullquote",
    Noquote => "noquote",
    Nosort => "nosort",
    Nospace => "nospace",
    Plusdirs => "plusdirs",
    Typeahead => "typeahead",
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
struct CompOptions(u16);

impl CompOptions {
    fn contains(self, option: CompOption) -> bool {
        self.0 & (1 << option as u8) != 0
    }
    fn set(&mut self, option: CompOption, enabled: bool) {
        let bit = 1 << option as u8;
        if enabled {
            self.0 |= bit;
        } else {
            self.0 &= !bit;
        }
    }
}

#[derive(Clone, Default)]
pub struct Registry {
    commands: BTreeMap<String, Registered>,
    special: [Option<Registered>; 3],
    // GNU's first registration changes how removal of an absent name is reported.
    initialized: bool,
    active: Option<(CompOptions, String, String)>,
}

impl Registry {
    fn is_empty(&self) -> bool {
        self.commands.is_empty() && self.special.iter().all(Option::is_none)
    }

    fn clear(&mut self) {
        self.commands.clear();
        self.special = [None, None, None];
    }

    fn upsert(&mut self, target: &Target<'_>, spec: Registered) {
        match target {
            Target::Command(name) => {
                if let Some(slot) = self.commands.get_mut(name.as_ref()) {
                    *slot = spec;
                } else {
                    self.commands.insert(name.as_ref().to_owned(), spec);
                }
            }
            _ => self.special[target.special_index().unwrap()] = Some(spec),
        }
    }

    fn get_mut(&mut self, target: &Target<'_>) -> Option<&mut Registered> {
        match target {
            Target::Command(name) => self.commands.get_mut(name.as_ref()),
            _ => self.special[target.special_index().unwrap()].as_mut(),
        }
    }

    fn remove(&mut self, target: &Target<'_>) {
        match target {
            Target::Command(name) => {
                self.commands.remove(name.as_ref());
            }
            _ => {
                self.special[target.special_index().unwrap()] = None;
            }
        }
    }
}

// Options belong to the named target. The shared allocation identifies a
// registration across loader callbacks, even when a replacement looks identical.
#[derive(Clone)]
struct Registered {
    definition: Rc<Spec>,
    options: CompOptions,
}

#[derive(Clone, Default, PartialEq, Eq)]
struct Spec {
    actions: CompActions,
    options: CompOptions,
    words: Option<Rc<WordList>>,
    glob: Option<String>,
    function: Option<String>,
    command: Option<String>,
    prefix: Option<String>,
    suffix: Option<String>,
    filter: Option<String>,
}

pub(crate) struct WordList {
    source: String,
    literal: bool,
    queried: std::cell::Cell<bool>,
    offsets: std::cell::OnceCell<Box<[(usize, usize)]>>,
}

impl PartialEq for WordList {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}
impl Eq for WordList {}

impl WordList {
    fn new(source: String) -> Self {
        // A block without an early exit compiles to vector comparisons.
        let special = |block: &[u8]| {
            block.iter().fold(false, |found, b| {
                found | matches!(b, b'\'' | b'"' | b'\\' | b'$' | b'`' | b'~' | b'{' | b'}')
            })
        };
        let literal = !source.as_bytes().chunks(64).any(special);
        Self {
            source,
            literal,
            queried: Default::default(),
            offsets: Default::default(),
        }
    }

    fn literal_matches<'a>(
        source: &'a str,
        prefix: &'a str,
        ifs: &'a str,
    ) -> impl Iterator<Item = &'a str> {
        let default = ifs == crate::word::DEFAULT_IFS;
        let mut ordinary = default.then(|| crate::word::default_fields(source));
        let mut custom = source
            .split(move |c| ifs.contains(c))
            .filter(|w| !w.is_empty());
        std::iter::from_fn(move || match &mut ordinary {
            Some(words) => words.next(),
            None => custom.next(),
        })
        .filter(move |word| word.starts_with(prefix))
    }

    // On the first Tab there is no index. Skip fields preceding the first
    // possible match, then visit each remaining field once even for dense hits.
    pub(crate) fn first_tab_matches<'a>(
        &'a self,
        prefix: &'a str,
        ifs: &'a str,
    ) -> impl Iterator<Item = &'a str> {
        let mut source = self.source.as_str();
        if self.search_field_starts(prefix, ifs) {
            source = memchr::memmem::find(source.as_bytes(), prefix.as_bytes()).map_or("", |hit| {
                if hit == 0 || matches!(source.as_bytes()[hit - 1], b' ' | b'\t' | b'\n') {
                    &source[hit..]
                } else {
                    let tail = &source[hit + prefix.len()..];
                    memchr::memchr3(b' ', b'\t', b'\n', tail.as_bytes())
                        .map_or("", |end| &tail[end + 1..])
                }
            });
        }
        Self::literal_matches(source, prefix, ifs)
    }

    // Read immutable words without building an index, expanding shell code or
    // keeping the editor busy when a new key arrives.
    pub(crate) fn inline_first(
        &self,
        prefix: &str,
        ifs: &str,
        keep_order: bool,
        waiting: &dyn Fn() -> bool,
    ) -> Result<Option<String>, ()> {
        // A single field can exceed the entire interactive budget before the
        // iterator yields it. Explicit Tab can still handle arbitrary lists.
        if self.source.len() > 256 * 1024 {
            return Err(());
        }
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(4);
        let mut best = None;
        // For long lists, search a selective literal directly. Keep checking the
        // time budget per field when the generator must visit every field.
        let query = if self.search_field_starts(prefix, ifs) {
            prefix
        } else {
            ""
        };
        for (i, word) in self.ordered_matches(query, ifs).enumerate() {
            if i.is_multiple_of(128) && (waiting() || std::time::Instant::now() >= deadline) {
                return Err(());
            }
            if !word.starts_with(prefix) {
                continue;
            }
            if word.len() > 4096 {
                return Err(());
            }
            if !word.chars().any(char::is_control) {
                if keep_order || word == prefix {
                    return Ok(Some(word.to_owned()));
                }
                if best.is_none_or(|old| word < old) {
                    best = Some(word);
                }
            }
        }
        Ok(best.map(str::to_owned))
    }

    fn search_field_starts(&self, prefix: &str, ifs: &str) -> bool {
        ifs == crate::word::DEFAULT_IFS
            && prefix.len() >= 4
            && self.source.len() >= 8192
            && !prefix.bytes().any(|b| matches!(b, b' ' | b'\t' | b'\n'))
    }

    // Search selective prefixes directly in declaration order. A hit is a
    // candidate only at a field boundary. A separator-free needle cannot
    // overlap a valid match in the following field.
    pub(crate) fn ordered_matches<'a>(
        &'a self,
        prefix: &'a str,
        ifs: &'a str,
    ) -> impl Iterator<Item = &'a str> {
        let separator = |b| matches!(b, b' ' | b'\t' | b'\n');
        let mut hits = self
            .search_field_starts(prefix, ifs)
            .then(|| memchr::memmem::find_iter(self.source.as_bytes(), prefix.as_bytes()));
        let mut fields = Self::literal_matches(&self.source, prefix, ifs);
        std::iter::from_fn(move || {
            let Some(hits) = &mut hits else {
                return fields.next();
            };
            let start = hits.find(|&i| i == 0 || separator(self.source.as_bytes()[i - 1]))?;
            let tail = &self.source[start + prefix.len()..];
            let len = memchr::memchr3(b' ', b'\t', b'\n', tail.as_bytes()).unwrap_or(tail.len());
            Some(&self.source[start..start + prefix.len() + len])
        })
    }

    pub(crate) fn sorted_matches<'a>(&'a self, prefix: &'a str, ifs: &'a str) -> Vec<&'a str> {
        Self::sort_words(self.first_tab_matches(prefix, ifs))
    }

    fn sort_words<'a>(mut matches: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
        let Some(mut previous) = matches.next() else {
            return Vec::new();
        };
        let mut words = vec![previous];
        let mut ascending = true;
        let mut descending = true;
        for word in matches {
            if ascending || descending {
                match previous.cmp(word) {
                    std::cmp::Ordering::Equal => continue,
                    std::cmp::Ordering::Greater => ascending = false,
                    std::cmp::Ordering::Less => descending = false,
                }
                previous = word;
            }
            words.push(word);
        }
        if ascending {
            return words;
        }
        if descending {
            words.reverse();
            return words;
        }
        Self::sort_distinct(words)
    }

    fn sort_distinct(mut words: Vec<&str>) -> Vec<&str> {
        // A static definition may repeat the same few candidates thousands of times.
        // Sort only the distinct borrowed words before allocating visible choices.
        {
            let mut seen =
                foldhash::HashSet::with_capacity_and_hasher(words.len(), Default::default());
            words.retain(|word| seen.insert(*word));
        }
        let mut indices: Vec<_> = (0..words.len()).collect();
        crate::pattern::sort_bytes(&words, &mut indices);
        indices.into_iter().map(|i| words[i]).collect()
    }

    // Delay indexing until a large immutable list is reused. compgen still
    // traverses the original words in declaration order and observes live IFS.
    pub(crate) fn indexed(&self, prefix: &str, ifs: &str) -> Option<&[(usize, usize)]> {
        if ifs != crate::word::DEFAULT_IFS
            || self.source.len() < 8192
            || !self.queried.replace(true)
        {
            return None;
        }
        let index = self.offsets.get_or_init(|| {
            let base = self.source.as_ptr() as usize;
            Self::sort_words(crate::word::default_fields(&self.source))
                .into_iter()
                .map(|word| (word.as_ptr() as usize - base, word.len()))
                .collect()
        });
        let start = index.partition_point(|&r| self.word(r) < prefix);
        let matches = &index[start..];
        Some(&matches[..matches.partition_point(|&r| self.word(r).starts_with(prefix))])
    }

    pub(crate) fn word(&self, (start, len): (usize, usize)) -> &str {
        &self.source[start..start + len]
    }

    fn append_matches(
        &self,
        out: &mut Vec<String>,
        prefix: &str,
        rest_matches: Option<&dyn Fn(&str) -> bool>,
        last: u8,
        session: &mut Session,
    ) -> Result<(), crate::expansion::Error> {
        let ifs = session.ifs();
        if self.literal {
            let words = Self::literal_matches(&self.source, prefix, &ifs);
            match rest_matches {
                Some(rest) => out.extend(words.filter(|w| rest(w)).map(str::to_owned)),
                None => out.extend(words.map(str::to_owned)),
            }
        } else {
            let items = parser::completion_words::parse(&self.source, &ifs)
                .map_err(|_| "invalid completion word list")?;
            let captured = std::cell::Cell::new(None);
            let mut env = crate::expansion::Expansion::new(session, last, &captured);
            for word in items {
                out.extend(
                    env.fields_with_glob(word, false)?.into_iter().filter(|w| {
                        w.starts_with(prefix) && rest_matches.is_none_or(|rest| rest(w))
                    }),
                );
            }
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Target<'a> {
    Command(std::borrow::Cow<'a, str>),
    Default,
    Empty,
    Initial,
}

impl Target<'_> {
    const SPECIAL: [Target<'static>; 3] = [Target::Default, Target::Empty, Target::Initial];

    fn special_index(&self) -> Option<usize> {
        match self {
            Self::Command(_) => None,
            Self::Default => Some(0),
            Self::Empty => Some(1),
            Self::Initial => Some(2),
        }
    }

    fn diagnostic_name(&self) -> &str {
        match self {
            Self::Command(name) => name,
            Self::Default => "_DefaultCmD_",
            Self::Empty => "_EmptycmD_",
            Self::Initial => "_InitialWorD_",
        }
    }

    fn argument(&self) -> String {
        match self {
            Self::Command(name) if name.starts_with('-') => format!("-- {}", shell_quote(name)),
            Self::Command(name) => shell_quote(name),
            Self::Default => "-D".into(),
            Self::Empty => "-E".into(),
            Self::Initial => "-I".into(),
        }
    }
}

use crate::word::quote::shell_quote;

#[derive(Default)]
struct Request<'a> {
    spec: Spec,
    options: Vec<(bool, CompOption)>,
    operands: &'a [String],
    special: Option<Target<'static>>,
    destination: Option<String>,
    print: bool,
    remove: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CompBuiltin {
    Complete,
    Compgen,
    Compopt,
}

impl CompBuiltin {
    fn from_name(name: &str) -> Self {
        match name {
            "complete" => Self::Complete,
            "compgen" => Self::Compgen,
            "compopt" => Self::Compopt,
            _ => unreachable!("registered completion builtin"),
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Compgen => "compgen",
            Self::Compopt => "compopt",
        }
    }
}

impl<'a> Request<'a> {
    fn parse(builtin: CompBuiltin, args: &'a [String]) -> Result<Self, String> {
        let mut result = Self::default();
        let mut idx = 0;
        while let Some(arg) = args.get(idx) {
            if arg == "--" {
                result.operands = &args[idx + 1..];
                break;
            }
            let plus = builtin == CompBuiltin::Compopt && arg.starts_with('+');
            if !(arg.starts_with('-') || plus) || arg.len() < 2 {
                result.operands = &args[idx..];
                break;
            }
            idx += 1;
            let mut flags = arg[1..].chars();
            while let Some(flag) = flags.next() {
                let mut value = || -> Result<&'a str, String> {
                    if flags.as_str().is_empty() {
                        let next = args
                            .get(idx)
                            .map(String::as_str)
                            .ok_or_else(|| format!("-{flag} requires an argument"))?;
                        idx += 1;
                        Ok(next)
                    } else {
                        let text = flags.as_str();
                        flags = "".chars();
                        Ok(text)
                    }
                };
                match flag {
                    'D' | 'E' | 'I' if builtin != CompBuiltin::Compgen => {
                        // Bash gives -D precedence over -E, and -E over -I.
                        let target = match flag {
                            'D' => Target::Default,
                            'E' => Target::Empty,
                            _ => Target::Initial,
                        };
                        if result.special.as_ref().is_none_or(|old| old > &target) {
                            result.special = Some(target);
                        }
                    }
                    'p' if builtin == CompBuiltin::Complete => result.print = true,
                    'r' if builtin == CompBuiltin::Complete => result.remove = true,
                    'o' => {
                        let option = value()?;
                        let option = CompOption::parse(option)
                            .ok_or_else(|| format!("unknown completion option: {option}"))?;
                        if !plus {
                            result.spec.options.set(option, true);
                        }
                        result.options.push((!plus, option));
                    }
                    _ if builtin == CompBuiltin::Compopt => {
                        return Err(format!("invalid option: {flag}"));
                    }
                    'A' => {
                        let action = value()?;
                        result.spec.actions.insert(
                            CompAction::parse(action).ok_or_else(|| {
                                format!("unsupported completion action: {action}")
                            })?,
                        );
                    }
                    'W' => result.spec.words = Some(Rc::new(WordList::new(value()?.to_owned()))),
                    'V' if builtin == CompBuiltin::Compgen => {
                        let name = value()?;
                        if !crate::word::is_identifier(name) {
                            return Err(format!("{name}: invalid identifier"));
                        }
                        result.destination = Some(name.to_owned());
                    }
                    'G' => result.spec.glob = Some(value()?.to_owned()),
                    'P' => result.spec.prefix = Some(value()?.to_owned()),
                    'S' => result.spec.suffix = Some(value()?.to_owned()),
                    'X' => result.spec.filter = Some(value()?.to_owned()),
                    'F' => result.spec.function = Some(value()?.to_owned()),
                    'C' => result.spec.command = Some(value()?.to_owned()),
                    _ => result.spec.actions.insert(
                        CompAction::short(flag)
                            .ok_or_else(|| format!("invalid option: -{flag}"))?,
                    ),
                }
            }
        }
        Ok(result)
    }

    fn has_targets(&self) -> bool {
        self.special.is_some() || !self.operands.is_empty()
    }
}

impl Spec {
    fn native_generator(&self, options: CompOptions) -> Option<Generated> {
        // Shell code, filters and affixes can change the words or their order.
        if self.glob.is_some()
            || self.function.is_some()
            || self.command.is_some()
            || self.prefix.is_some()
            || self.suffix.is_some()
            || self.filter.is_some()
        {
            return None;
        }
        let file_options = [
            CompOption::Filenames,
            CompOption::Dirnames,
            CompOption::Plusdirs,
        ]
        .iter()
        .any(|o| options.contains(*o));
        let source = match self.words.as_ref() {
            Some(list) if self.actions.0 == 0 && list.literal && !file_options => {
                complete::Source::LiteralWords {
                    source: Rc::clone(list),
                    keep_order: options.contains(CompOption::Nosort),
                }
            }
            None if self.actions.only(CompAction::File) => complete::Source::Files,
            None if self.actions.only(CompAction::Directory) => complete::Source::Directories,
            None if self.actions.only(CompAction::Command)
                && !file_options
                && !options.contains(CompOption::Nosort) =>
            {
                complete::Source::Commands
            }
            _ => return None,
        };
        Some(Generated {
            deferred_files: Vec::new(),
            origins: None,
            literal_slashes: if matches!(source, complete::Source::LiteralWords { .. }) {
                complete::LiteralSlashes::All
            } else {
                complete::LiteralSlashes::Indices(complete::MarkedRows::default())
            },
            unmarked: complete::MarkedRows::default(),
            source,
            nosort: options.contains(CompOption::Nosort),
            noquote: options.contains(CompOption::Noquote),
            nospace: options.contains(CompOption::Nospace),
            filenames_fallback: options.contains(CompOption::Default)
                && !options.contains(CompOption::Bashdefault),
            fallback: options.contains(CompOption::Default)
                || options.contains(CompOption::Bashdefault),
        })
    }

    fn write_definition(
        &self,
        target: &Target<'_>,
        options: CompOptions,
        line: &mut String,
        out: &mut dyn Write,
    ) -> io::Result<()> {
        line.clear();
        line.push_str("complete");
        for option in CompOption::ALL {
            if options.contains(*option) {
                line.push_str(" -o ");
                line.push_str(option.name());
            }
        }
        for &action in CompAction::DISPLAY_ORDER {
            if self.actions.contains(action) {
                line.push(' ');
                line.push_str(action.flag());
            }
        }
        for (flag, arg) in [
            ('G', self.glob.as_deref()),
            ('W', self.words.as_ref().map(|list| list.source.as_str())),
            ('P', self.prefix.as_deref()),
            ('S', self.suffix.as_deref()),
            ('X', self.filter.as_deref()),
            ('C', self.command.as_deref()),
            ('F', self.function.as_deref()),
        ] {
            if let Some(arg) = arg {
                line.push_str(" -");
                line.push(flag);
                line.push(' ');
                if flag == 'F' {
                    line.push_str(&shell_quote(arg));
                } else {
                    crate::word::quote::push_single_quote(line, arg);
                }
            }
        }
        line.push(' ');
        line.push_str(&target.argument());
        line.push('\n');
        out.write_all(line.as_bytes())
    }

    fn candidates(
        &self,
        session: &mut Session,
        prefix: &str,
        last: u8,
        context: Option<&complete::Context<'_>>,
        registered: Option<(&mut CompOptions, Option<String>)>,
        mut origins: Option<&mut foldhash::HashMap<String, complete::Origin>>,
    ) -> Result<(Vec<String>, bool), crate::expansion::Error> {
        let original_prefix = prefix;
        let callback_prefix = if context.is_some() {
            complete::callback_word(prefix)
        } else {
            prefix
        };
        // A callback usually passes the word to compgen as it was typed. Bash
        // matches lists without its quotes, but looks up commands and accounts
        // by the literal argument. Files have their own rule below.
        // Few names are longer than this. Select by the start of a long word,
        // and read the rest of it only if a name is left.
        let mut end = prefix.len().min(128);
        while !prefix.is_char_boundary(end) {
            end -= 1;
        }
        let head = &prefix[..end];
        let quoted = memchr::memchr3(b'\\', b'\'', b'"', head.as_bytes()).is_some();
        let shortened = context.is_none() && !quoted && end < prefix.len();
        let full = std::cell::LazyCell::new(|| {
            // Bash removes the opening quote of a compgen word and then reads the
            // rest from outside quotes.
            let word = match context {
                None => original_prefix
                    .strip_prefix(['\'', '"'])
                    .unwrap_or(original_prefix),
                Some(_) => original_prefix,
            };
            complete::dequote(word)
        });
        let prefix = if context.is_some() || quoted {
            full.as_ref()
        } else {
            head
        };
        let rest_matches = |name: &str| !shortened || name.starts_with(full.as_ref());
        let matches = |name: &str| name.starts_with(prefix) && rest_matches(name);
        // These collect or sort every match, so they need the whole word.
        let names_prefix = || if shortened { full.as_ref() } else { prefix };
        let literal = if context.is_some() {
            prefix
        } else {
            original_prefix
        };
        let options = registered.as_ref().map_or(self.options, |(opts, _)| **opts);
        let mut reload = false;
        let mut words = Vec::new();
        for action in self.actions.iter() {
            let begin = words.len();
            // Every name in a fixed list is shorter than this.
            if prefix.len() >= FIXED_NAME_MAX
                && matches!(
                    action,
                    CompAction::Builtin
                        | CompAction::Keyword
                        | CompAction::Enabled
                        | CompAction::Disabled
                        | CompAction::Helptopic
                        | CompAction::Binding
                        | CompAction::Shopt
                        | CompAction::Setopt
                        | CompAction::Signal
                )
            {
                continue;
            }
            match action {
                CompAction::Alias => {
                    words.extend(session.aliases.names().filter(|n| matches(n)).cloned())
                }
                CompAction::Arrayvar => {
                    words.extend(session.array_names().into_iter().filter(|n| matches(n)))
                }
                CompAction::Shopt | CompAction::Setopt => words.extend(
                    session
                        .options(action == CompAction::Setopt)
                        .map(|(k, _)| k)
                        .filter(|k| k.starts_with(prefix))
                        .map(str::to_owned),
                ),
                CompAction::Job | CompAction::Running | CompAction::Stopped => {
                    words.extend(session.jobs.completion_names(
                        match action {
                            CompAction::Job => "job",
                            CompAction::Running => "running",
                            _ => "stopped",
                        },
                        names_prefix(),
                    ))
                }
                CompAction::User => words.extend(complete::user_names(literal)),
                CompAction::Group => words.extend(complete::group_names(literal)),
                CompAction::Service => words.extend(complete::service_names(literal)),
                CompAction::Signal => words.extend(complete::signal_names(prefix)),
                CompAction::Hostname => words.extend(complete::host_names(names_prefix(), session)),
                CompAction::Command => {
                    let (names, directory) =
                        complete::command_names(literal, session, true, Default::default());
                    if let Some(map) = origins.as_deref_mut() {
                        for name in &names {
                            let kind = if directory && name == literal {
                                complete::Origin::Directory
                            } else if literal.contains('/') {
                                complete::Origin::Path
                            } else {
                                complete::Origin::Command
                            };
                            map.insert(name.clone(), kind);
                        }
                    }
                    words.extend(names);
                    continue;
                }
                CompAction::Directory | CompAction::File => {
                    let decoded;
                    let path = if context.is_none() {
                        decoded = session
                            .completions
                            .path_word(literal, action == CompAction::File);
                        decoded.as_ref()
                    } else {
                        prefix
                    };
                    let files = complete::generated_files(
                        path,
                        action == CompAction::Directory,
                        false,
                        true,
                        session,
                    );
                    if context.is_none() || options.contains(CompOption::Nosort) {
                        words.extend(crate::pattern::sorted_names(files));
                    } else {
                        words.extend(files);
                    }
                }
                CompAction::Enabled | CompAction::Disabled | CompAction::Helptopic => {
                    words.extend(
                        execute::builtin_names()
                            .iter()
                            .copied()
                            .filter(|n| {
                                n.starts_with(prefix)
                                    && (action == CompAction::Helptopic
                                        || (action == CompAction::Disabled)
                                            == session.disabled_builtins.contains(*n))
                            })
                            .map(str::to_owned),
                    );
                }
                CompAction::Binding => words.extend(
                    crate::editor::bindings::names()
                        .filter(|n| n.starts_with(prefix))
                        .map(str::to_owned),
                ),
                CompAction::Builtin | CompAction::Keyword => {
                    let names = if action == CompAction::Builtin {
                        execute::builtin_names()
                    } else {
                        KEYWORDS
                    };
                    words.extend(
                        names
                            .iter()
                            .filter(|n| n.starts_with(prefix))
                            .map(|s| (*s).to_owned()),
                    );
                }
                CompAction::Function => {
                    if !shortened || session.functions.names(prefix).next().is_some() {
                        words.extend(session.functions.names(names_prefix()).cloned());
                    }
                }
                CompAction::Variable => words.extend(session.variable_names(names_prefix())),
                CompAction::Export => words.extend(session.exported_names(names_prefix())),
            }
            if let Some(map) = origins.as_deref_mut() {
                let kind = match action {
                    CompAction::Alias
                    | CompAction::Builtin
                    | CompAction::Enabled
                    | CompAction::Function
                    | CompAction::Command => complete::Origin::Command,
                    CompAction::File => complete::Origin::Path,
                    CompAction::Directory => complete::Origin::Directory,
                    _ => continue,
                };
                map.extend(words[begin..].iter().cloned().map(|w| (w, kind)));
            }
        }
        let begin = words.len();
        if let Some(glob) = &self.glob {
            words.extend(pattern::pathnames(
                glob,
                &session.shopt.glob.for_completion(),
                &|k| session.get(k),
            ));
        }
        if let Some(map) = origins {
            map.extend(
                words[begin..]
                    .iter()
                    .cloned()
                    .map(|w| (w, complete::Origin::Path)),
            );
        }
        if let Some(list) = &self.words {
            let rest: Option<&dyn Fn(&str) -> bool> =
                if shortened { Some(&rest_matches) } else { None };
            list.append_matches(&mut words, prefix, rest, last, session)?;
        }
        if let Some(func) = &self.function {
            if !session.functions.contains_key(func) {
                return Err("completion function not found".into());
            }
            // A nested compgen runs inside the active Tab callback. Only a new
            // registered target installs its own options and restores the parent.
            let parent = registered.and_then(|(opts, target)| {
                target.map(|target| {
                    (
                        session.completions.active.replace((
                            *opts,
                            target,
                            original_prefix.to_owned(),
                        )),
                        opts,
                    )
                })
            });
            let (reply, retry) = callback(session, func, callback_prefix, last, context);
            reload = retry;
            words.extend(reply);
            if let Some((parent, active_options)) = parent
                && let Some((options, _, _)) =
                    std::mem::replace(&mut session.completions.active, parent)
            {
                *active_options = options;
            }
        }
        if let Some(command) = &self.command {
            words.extend(command_callback(
                session,
                command,
                callback_prefix,
                last,
                context,
            )?);
        }
        if let Some(filter) = &self.filter {
            // With extglob, `!(...)` is a pattern rather than negation (Bash's
            // filter_stringlist).
            let (invert, filter) = filter
                .strip_prefix('!')
                .filter(|s| !(session.shopt.glob.extglob && s.starts_with('(')))
                .map_or((false, filter.as_str()), |s| (true, s));
            let extended = session.shopt.glob.extglob;
            let mut expanded = String::new();
            let mut chars = filter.chars();
            while let Some(c) = chars.next() {
                match c {
                    '&' => {
                        for p in literal.chars() {
                            if matches!(p, '\\' | '*' | '?' | '[' | ']')
                                || (extended && matches!(p, '(' | ')' | '|' | '@' | '!' | '+'))
                            {
                                expanded.push('\\');
                            }
                            expanded.push(p);
                        }
                    }
                    '\\' => {
                        expanded.push(c);
                        if let Some(c) = chars.next() {
                            expanded.push(c);
                        }
                    }
                    _ => expanded.push(c),
                }
            }
            if session.shopt.nocasematch {
                let matcher = pattern::extended::Pattern::insensitive(
                    &expanded,
                    extended,
                    session.character_locale(),
                );
                words.retain(|w| matcher.accepts(w, false) == invert);
            } else if let Some(matcher) = extended
                .then(|| pattern::extended::Pattern::new(&expanded))
                .flatten()
            {
                words.retain(|w| matcher.accepts(w, false) == invert);
            } else {
                let matcher = pattern::Matcher::new(expanded);
                words.retain(|w| matcher.matches(w) == invert);
            }
        }
        if self.prefix.is_some() || self.suffix.is_some() {
            for w in &mut words {
                if let Some(p) = &self.prefix {
                    w.insert_str(0, p);
                }
                if let Some(s) = &self.suffix {
                    w.push_str(s);
                }
            }
        }
        Ok((words, reload))
    }
}

struct CallbackContext<'a> {
    name: &'a str,
    previous: &'a str,
    line: &'a str,
    point: usize,
    key: u8,
    kind: u8,
}

impl<'a> CallbackContext<'a> {
    fn new(context: Option<&'a complete::Context<'a>>) -> Self {
        match context {
            Some(c) => Self {
                name: &c.words[0],
                previous: c.current.checked_sub(1).map_or("", |i| c.words[i].as_str()),
                line: &c.line[c.command_start..c.command_end],
                point: c.line[c.command_start..c.cursor].chars().count(),
                key: c.key,
                kind: if matches!(c.tab, complete::Tab::List | complete::Tab::Picker) {
                    b'?'
                } else {
                    b'\t'
                },
            },
            None => Self {
                name: "compgen",
                previous: "",
                line: "",
                point: 0,
                key: 0,
                kind: 0,
            },
        }
    }
}

fn command_callback(
    session: &mut Session,
    command: &str,
    prefix: &str,
    last: u8,
    context: Option<&complete::Context<'_>>,
) -> Result<Vec<String>, crate::expansion::Error> {
    let CallbackContext {
        name,
        previous,
        line,
        point,
        key,
        kind,
    } = CallbackContext::new(context);
    // Only the registered command is shell source. Append the three arguments as literals.
    let mut source = command.to_owned();
    for arg in [name, prefix, previous] {
        source.push(' ');
        crate::word::quote::push_single_quote(&mut source, arg);
    }
    let program = parser::parse_final(&source).map_err(|_| "invalid completion command")?;
    let old = session.bind(&[
        ("COMP_LINE".into(), line.into()),
        ("COMP_POINT".into(), point.to_string()),
        ("COMP_TYPE".into(), kind.to_string()),
        ("COMP_KEY".into(), key.to_string()),
    ]);
    let result = crate::capture_substitution(session, &program, last);
    session.restore(old);
    let (text, _) = result?;
    let mut values = Vec::new();
    let mut start = 0;
    for (i, c) in text.char_indices() {
        if c == '\n' && !text[..i].ends_with('\\') {
            if start < i {
                values.push(text[start..i].to_owned());
            }
            start = i + 1;
        }
    }
    if start < text.len() {
        values.push(text[start..].to_owned());
    }
    Ok(values)
}

fn callback(
    session: &mut Session,
    func: &str,
    prefix: &str,
    last: u8,
    context: Option<&complete::Context<'_>>,
) -> (Vec<String>, bool) {
    let old = session.save_variables(&[
        "COMP_LINE",
        "COMP_POINT",
        "COMP_WORDS",
        "COMP_CWORD",
        "COMP_TYPE",
        "COMP_KEY",
        "COMPREPLY",
    ]);
    let fields = CallbackContext::new(context);
    let args = vec![
        func.to_owned(),
        fields.name.to_owned(),
        prefix.to_owned(),
        fields.previous.to_owned(),
    ];
    session.assign("COMP_LINE", fields.line);
    session.assign("COMP_POINT", &fields.point.to_string());
    session.assign("COMP_TYPE", itoa::Buffer::new().format(fields.kind));
    session.assign("COMP_KEY", itoa::Buffer::new().format(fields.key));
    if let Some(c) = context {
        session.assign("COMP_CWORD", &c.current.to_string());
        session.replace_array("COMP_WORDS", c.words.clone());
    } else {
        session.assign("COMP_CWORD", "-1");
        session.replace_array("COMP_WORDS", Vec::new());
    }
    session.replace_array("COMPREPLY", Vec::new());
    let flow = crate::call_function(session, args, last, false);
    let values = if matches!(
        flow,
        crate::Flow::Unwind(_)
            | crate::Flow::NextInput(_)
            | crate::Flow::Discard(_)
            | crate::Flow::Exit(_)
    ) {
        Vec::new()
    } else {
        session.take_completion_reply()
    };
    session.restore(old);
    (values, matches!(flow, crate::Flow::Continue(124)))
}

fn set_options(
    options: &mut CompOptions,
    changes: &[(bool, CompOption)],
    target: &str,
    out: &mut dyn Write,
) -> io::Result<()> {
    if changes.is_empty() {
        write!(out, "compopt")?;
        for &opt in CompOption::ALL {
            if opt == CompOption::Typeahead && !options.contains(opt) {
                continue;
            }
            write!(
                out,
                " {}o {}",
                if options.contains(opt) { "-" } else { "+" },
                opt.name()
            )?;
        }
        if !target.is_empty() {
            write!(out, " {target}")?;
        }
        writeln!(out)?;
    } else {
        for (enable, opt) in changes {
            options.set(*opt, *enable);
        }
    }
    Ok(())
}

fn apply(
    request: Request<'_>,
    builtin: CompBuiltin,
    session: &mut Session,
    last: u8,
    out: &mut dyn Write,
) -> io::Result<u8> {
    if builtin == CompBuiltin::Compgen {
        let prefix = request.operands.first().map_or("", String::as_str);
        let mut words = match request
            .spec
            .candidates(session, prefix, last, None, None, None)
        {
            Ok((words, _)) => words,
            Err(error) => {
                diagnostic!("compgen: {error}");
                return Ok(1);
            }
        };
        let options = &request.spec.options;
        if options.contains(CompOption::Plusdirs)
            || words.is_empty() && options.contains(CompOption::Dirnames)
        {
            words.extend(complete::file_names(
                &session.completions.path_word(prefix, false),
                true,
                false,
                session,
            ));
        }
        if words.is_empty() && options.contains(CompOption::Default) {
            words = complete::file_names(
                &session.completions.path_word(prefix, false),
                false,
                false,
                session,
            );
        }
        if let Some(name) = request.destination {
            return match session.store_completions(&name, words) {
                Ok(matched) => Ok(u8::from(!matched)),
                Err(error) => {
                    diagnostic!("compgen: {name}: {error}");
                    Ok(1)
                }
            };
        }
        if words.is_empty() {
            return Ok(1);
        }
        // A short list fits on the stack.
        let mut buffer = [0; 256];
        let mut free = &mut buffer[..];
        if words.len() <= 8
            && words
                .iter()
                .all(|w| free.write_all(w.as_bytes()).is_ok() && free.write_all(b"\n").is_ok())
        {
            let used = 256 - free.len();
            out.write_all(&buffer[..used])?;
            return Ok(0);
        }
        let mut output = io::BufWriter::with_capacity(8192, out);
        for word in &words {
            output.write_all(word.as_bytes())?;
            output.write_all(b"\n")?;
        }
        output.flush()?;
        return Ok(0);
    }
    let has_targets = request.has_targets();
    if builtin == CompBuiltin::Complete
        && request.remove
        && !request.print
        && (!has_targets || !session.completions.initialized)
    {
        session.completions.clear();
        return Ok(0);
    }
    if builtin == CompBuiltin::Complete && !has_targets {
        if !request.print && request.spec != Spec::default() {
            diagnostic!("complete: a command name or a default target is required");
            return Ok(2);
        }
        let mut line = String::new();
        for (name, spec) in &session.completions.commands {
            spec.definition.write_definition(
                &Target::Command(std::borrow::Cow::Borrowed(name.as_str())),
                spec.options,
                &mut line,
                out,
            )?;
        }
        for (idx, spec) in session.completions.special.iter().enumerate() {
            if let Some(spec) = spec {
                spec.definition.write_definition(
                    &Target::SPECIAL[idx],
                    spec.options,
                    &mut line,
                    out,
                )?;
            }
        }
        return Ok(0);
    }
    if builtin == CompBuiltin::Compopt && !has_targets {
        if let Some((options, target, _)) = session.completions.active.as_mut() {
            if request
                .options
                .iter()
                .any(|(_, option)| *option == CompOption::Typeahead)
            {
                diagnostic!("compopt: register typeahead before the callback starts");
                return Ok(1);
            }
            set_options(options, &request.options, target, out)?;
            return Ok(0);
        }
        diagnostic!("compopt: not currently executing completion function");
        return Ok(1);
    }
    if builtin == CompBuiltin::Complete && !(request.print || request.remove) {
        session.completions.initialized = true;
        let spec = Registered {
            options: request.spec.options,
            definition: Rc::new(request.spec),
        };
        if let Some(target) = request.special {
            session.completions.upsert(&target, spec);
        } else if let Some((last_name, rest)) = request.operands.split_last() {
            for name in rest {
                session.completions.upsert(
                    &Target::Command(std::borrow::Cow::Borrowed(name.as_str())),
                    spec.clone(),
                );
            }
            session.completions.upsert(
                &Target::Command(std::borrow::Cow::Borrowed(last_name.as_str())),
                spec,
            );
        }
        return Ok(0);
    }
    let mut status = 0;
    let mut line = String::new();
    let mut visit = |key: Target<'_>| -> io::Result<()> {
        let Some(spec) = session.completions.get_mut(&key) else {
            let name = builtin.name();
            diagnostic!(
                "{name}: {}: no completion specification",
                key.diagnostic_name()
            );
            status = 1;
            return Ok(());
        };
        if request.remove && !request.print {
            session.completions.remove(&key);
        } else if builtin == CompBuiltin::Complete {
            spec.definition
                .write_definition(&key, spec.options, &mut line, out)?;
        } else {
            set_options(&mut spec.options, &request.options, &key.argument(), out)?;
        }
        Ok(())
    };
    if let Some(target) = request.special {
        visit(target)?;
    } else {
        for name in request.operands {
            visit(Target::Command(std::borrow::Cow::Borrowed(name.as_str())))?;
        }
    }
    Ok(status)
}

fn no_generator_options(args: &[String]) -> bool {
    args.first()
        .is_none_or(|a| !a.starts_with('-') || a == "-" || a == "--")
}

pub(crate) fn capture_candidates(
    session: &mut Session,
    args: &[String],
    last: u8,
    out: &mut Vec<u8>,
) -> Option<u8> {
    if no_generator_options(args) {
        return Some(0);
    }
    let req = Request::parse(CompBuiltin::Compgen, args).ok()?;
    let spec = &req.spec;
    if req.destination.is_some()
        || spec.function.is_some()
        || spec.command.is_some()
        || spec.glob.is_some()
        || spec.words.as_ref().is_some_and(|list| !list.literal)
        || !spec.actions.iter().all(|a| {
            matches!(
                a,
                CompAction::File
                    | CompAction::Directory
                    | CompAction::Command
                    | CompAction::Variable
                    | CompAction::Function
                    | CompAction::Builtin
                    | CompAction::Keyword
                    | CompAction::Alias
            )
        })
    {
        return None;
    }
    apply(req, CompBuiltin::Compgen, session, last, out).ok()
}

pub fn run(name: &str, args: &[String], last: u8, session: &mut Session) -> u8 {
    let builtin = CompBuiltin::from_name(name);
    if builtin == CompBuiltin::Compgen && no_generator_options(args) {
        return 0;
    }
    let request = match Request::parse(builtin, args) {
        Ok(request) => request,
        Err(error) => {
            diagnostic!("{name}: {error}");
            return 2;
        }
    };
    if builtin == CompBuiltin::Compgen {
        // apply buffers the complete list and checks the final write.
        return apply(
            request,
            builtin,
            session,
            last,
            &mut crate::builtins::StdoutFd(Some(name)),
        )
        .unwrap_or(1);
    }
    if builtin == CompBuiltin::Complete
        && request.operands.is_empty()
        && request.special.is_none()
        && (!request.remove || request.print)
    {
        let mut out = crate::builtins::listing_stdout(name);
        return apply(request, builtin, session, last, &mut out)
            .and_then(|status| out.flush().map(|()| status))
            .unwrap_or(1);
    }
    apply(
        request,
        builtin,
        session,
        last,
        &mut crate::builtins::stdout_for(name),
    )
    .unwrap_or(1)
}

pub struct Generated {
    pub(crate) deferred_files: Vec<bool>,
    pub(crate) origins: Option<complete::Origins>,
    pub unmarked: complete::MarkedRows,
    pub(crate) literal_slashes: complete::LiteralSlashes,
    pub source: complete::Source,
    pub fallback: bool,
    pub filenames_fallback: bool,
    pub noquote: bool,
    pub nospace: bool,
    pub nosort: bool,
}

impl Registry {
    pub(crate) fn inline_generator(
        &self,
        command: Option<&str>,
        prefix: &str,
        session: &Session,
    ) -> Result<Option<Generated>, ()> {
        if self.is_empty() {
            return Ok(None);
        }
        let mut entry = self.lookup(command, prefix);
        if entry.is_none()
            && session.shopt.progcomp_alias
            && let Some(mut name) = command
        {
            let mut seen = BTreeSet::new();
            while let Some(alias) = session.aliases.get(name) {
                if seen.len() >= 32 || !seen.insert(name) {
                    return Err(());
                }
                name = alias.split_whitespace().next().ok_or(())?;
                if !name
                    .chars()
                    .all(|c| c.is_alphanumeric() || "/._-+".contains(c))
                {
                    return Err(());
                }
                entry = self.lookup(Some(name), prefix);
                if entry.is_some() {
                    break;
                }
            }
        }
        let Some((_, spec)) = entry else {
            return Ok(None);
        };
        if let Some(native) = spec.definition.native_generator(spec.options) {
            return Ok(Some(native));
        }
        // A fallback is conditional on an empty callback result. Never run a
        // function or speculate about that result while the user is typing.
        if matches!(command, Some("cd" | "pushd")) {
            Ok(None)
        } else {
            Err(())
        }
    }

    pub(crate) fn configured(
        &self,
        command: Option<&str>,
        prefix: &str,
        session: &Session,
    ) -> bool {
        !self.is_empty()
            && (self.lookup(command, prefix).is_some()
                || (session.shopt.progcomp_alias
                    && command.is_some_and(|cmd| session.aliases.get(cmd).is_some())))
    }

    fn path_word<'a>(&self, raw: &'a str, file: bool) -> std::borrow::Cow<'a, str> {
        let Some((_, _, original)) = &self.active else {
            return raw.into();
        };
        // File generators often receive printf %q output on top of shell quoting.
        let value = complete::dequote(raw);
        if file && original != raw && value.contains(['\\', '\'', '"']) {
            return complete::dequote(&value).into_owned().into();
        }
        value
    }
    pub(crate) fn literal_home(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|(_, _, raw)| literal_home_prefix(raw))
    }
    pub(crate) fn in_callback(&self) -> bool {
        self.active.is_some()
    }

    fn lookup<'a>(
        &'a self,
        command: Option<&'a str>,
        prefix: &str,
    ) -> Option<(Target<'a>, &'a Registered)> {
        self.lookup_except(command, prefix, None)
    }

    fn lookup_except<'a>(
        &'a self,
        command: Option<&'a str>,
        prefix: &str,
        previous: Option<&Rc<Spec>>,
    ) -> Option<(Target<'a>, &'a Registered)> {
        let keep = |entry: &'a Registered| {
            previous.is_none_or(|prev| !Rc::ptr_eq(prev, &entry.definition))
        };
        let get_cmd = |name: &str| {
            self.commands
                .get_key_value(name)
                .filter(|(_, entry)| keep(entry))
                .map(|(key, entry)| {
                    (
                        Target::Command(std::borrow::Cow::Borrowed(key.as_str())),
                        entry,
                    )
                })
        };
        let get_special = |idx: usize| {
            self.special[idx]
                .as_ref()
                .filter(|entry| keep(entry))
                .map(|entry| (Target::SPECIAL[idx].clone(), entry))
        };
        match command {
            Some(cmd) => get_cmd(cmd)
                .or_else(|| cmd.rsplit_once('/').and_then(|(_, base)| get_cmd(base)))
                .or_else(|| get_special(0)),
            None if prefix.is_empty() => get_special(1).or_else(|| get_special(2)),
            None => get_special(2),
        }
    }
}

pub fn for_tab(
    session: &mut Session,
    command: Option<&str>,
    prefix: &str,
    context: Option<&complete::Context<'_>>,
    tab: &mut complete::Tab,
    status: u8,
) -> Option<Generated> {
    if !session.shopt.progcomp || session.completions.is_empty() {
        return None;
    }
    let mut previous = None;
    let mut retries = 0;
    let mut alias_line = None::<(String, usize)>;
    let mut visited = BTreeSet::new();
    let mut types = foldhash::HashMap::default();
    let (spec, options, mut words) = loop {
        let (scanned, expanded);
        let (name, ctx) = if let Some((line, cursor)) = &alias_line {
            let original = context?;
            let mut current = complete::Context::scan(line, *cursor)?;
            current.key = original.key;
            current.tab = original.tab;
            scanned = current;
            expanded =
                scanned.programmable(&session.completion_breaks(), session.shopt.hostcomplete);
            (scanned.words.first().map(String::as_str), Some(&expanded))
        } else {
            (command, context)
        };
        let Some((target, registered)) =
            session
                .completions
                .lookup_except(name, prefix, previous.as_ref())
        else {
            let (name, ctx) = (name?, ctx?);
            if !session.shopt.progcomp_alias
                || visited.len() >= 32
                || !visited.insert(name.to_owned())
            {
                return None;
            }
            let alias = session.aliases.get(name)?;
            let at = ctx.command_start;
            if !ctx.line[at..].starts_with(name) {
                return None;
            }
            let mut line = ctx.line.to_owned();
            line.replace_range(at..at + name.len(), alias);
            alias_line = Some((line, ctx.cursor - name.len() + alias.len()));
            continue;
        };
        if let Some(generated) = registered.definition.native_generator(registered.options) {
            return Some(generated);
        }
        // Typeahead can skip drawing the first page, but queued Down must
        // reuse these choices even if the callback delegates to a fallback.
        if *tab == complete::Tab::Insert {
            *tab = complete::Tab::Preview;
        }
        let callback_target = registered
            .definition
            .function
            .is_some()
            .then(|| target.argument());
        let spec = Rc::clone(&registered.definition);
        let mut options = registered.options;
        types.clear();
        let scripted = spec.function.is_some()
            || spec.command.is_some()
            || spec.words.as_ref().is_some_and(|w| !w.literal);
        let sub_scope = session.substitutions.scope();
        let (words, reload) = crate::editor::preview::with_input(
            !scripted || options.contains(CompOption::Typeahead),
            || {
                let collect = spec.prefix.is_none() && spec.suffix.is_none();
                spec.candidates(
                    session,
                    prefix,
                    status,
                    ctx,
                    Some((&mut options, callback_target)),
                    collect.then_some(&mut types),
                )
            },
        )
        .unwrap_or_else(|error| {
            diagnostic!("completion: {error}");
            (Vec::new(), false)
        });
        session.substitutions.finish(sub_scope, &mut session.traps);
        if !reload {
            break (spec, options, words);
        }
        // Bash completion loaders return 124 after installing the real spec.
        retries += 1;
        if retries > 32 {
            diagnostic!("completion: possible retry loop");
            return None;
        }
        previous = Some(spec);
    };
    let allows_default =
        options.contains(CompOption::Default) || options.contains(CompOption::Bashdefault);
    let filenames = options.contains(CompOption::Filenames)
        || spec.actions.contains(CompAction::Directory)
        || spec.actions.contains(CompAction::File);
    let mut extra_directories = foldhash::HashSet::default();
    // Directory names from the shell need quotes even after a silent callback.
    let only_directories = words.is_empty();
    if options.contains(CompOption::Plusdirs)
        || (words.is_empty() && options.contains(CompOption::Dirnames))
    {
        let extra = complete::typed_directories(prefix, session);
        if session.bindings.unmarked_dirs || !filenames {
            extra_directories.extend(extra.iter().cloned());
        }
        types.extend(
            extra
                .iter()
                .cloned()
                .map(|w| (w, complete::Origin::Directory)),
        );
        words.extend(extra);
    }
    if words.is_empty() && allows_default {
        if options.contains(CompOption::Bashdefault) {
            return None;
        }
        return Some(Generated {
            deferred_files: Vec::new(),
            origins: None,
            source: complete::Source::Files,
            unmarked: complete::MarkedRows::default(),
            literal_slashes: complete::LiteralSlashes::Indices(complete::MarkedRows::default()),
            fallback: false,
            filenames_fallback: false,
            noquote: false,
            nospace: false,
            nosort: options.contains(CompOption::Nosort),
        });
    }
    // Classify the path the accepted word will name.
    let home = complete::home_spelling(
        session,
        prefix,
        &words,
        options.contains(CompOption::Noquote),
    );
    if options.contains(CompOption::Nosort) {
        // Borrow the candidates while recording first occurrences, then compact in place.
        if words.len() > 1 {
            let mut seen =
                foldhash::HashSet::with_capacity_and_hasher(words.len(), Default::default());
            let keep: Vec<_> = words
                .iter()
                .map(|word| seen.insert(word.as_str()))
                .collect();
            let mut keep = keep.into_iter();
            words.retain(|_| keep.next().unwrap());
        }
    } else {
        words = crate::pattern::sorted_unique(words);
    }
    // Only an actual directory can make two distinct callback spellings
    // produce the same marked insertion. Keep its first generator position.
    if filenames && !session.bindings.unmarked_dirs && words.iter().any(|w| w.ends_with('/')) {
        let marked: foldhash::HashSet<_> =
            words.iter().filter_map(|w| w.strip_suffix('/')).collect();
        let duplicates: foldhash::HashSet<_> = words
            .iter()
            .filter(|w| {
                !w.ends_with('/')
                    && marked.contains(w.as_str())
                    && filename_is_dir(session, w, home)
            })
            .cloned()
            .collect();
        if !duplicates.is_empty() {
            let mut kept = foldhash::HashSet::default();
            words.retain(|word| {
                let base = word.strip_suffix('/').unwrap_or(word);
                !duplicates.contains(base) || kept.insert(base.to_owned())
            });
        }
    }
    let mut unmarked = complete::MarkedRows::default();
    let mut literal_slashes = complete::MarkedRows::default();
    let mut deferred_files = Vec::new();
    // On the first Tab, adding a slash can extend the common prefix only
    // when the shortest candidate is the parent of every other candidate.
    let mark_all = context.is_none_or(|ctx| ctx.tab == complete::Tab::List);
    let directory_prefix = if filenames && !mark_all && words.len() > 1 {
        let (index, shortest) = words.iter().enumerate().min_by_key(|(_, w)| w.len())?;
        (!shortest.ends_with('/')
            && words.iter().all(|w| {
                w == shortest
                    || w.strip_prefix(shortest)
                        .is_some_and(|tail| tail.starts_with('/'))
            }))
        .then_some(index)
    } else {
        None
    };
    let check_files = filenames && (mark_all || words.len() == 1);
    let preview = filenames && !mark_all && words.len() > 1;
    // A directory slash can change the spelling displayed even in monochrome.
    // Resolve the first page and any candidate the picker could move ahead of it.
    let preview_word = if preview && !options.contains(CompOption::Nosort) {
        let common = complete::shared_prefix(words.first()?, words.last()?);
        let typed = if common.is_empty() {
            complete::dequote(prefix)
        } else {
            common.into()
        };
        Some(typed.trim_end_matches('/').to_owned())
    } else {
        None
    };
    let fold = (preview_word.is_some() && session.bindings.ignore_case)
        .then(|| session.character_locale());
    if check_files || preview || directory_prefix.is_some() || !extra_directories.is_empty() {
        let words_len = words.len();
        for (index, word) in words.iter_mut().enumerate() {
            if extra_directories.contains(word) {
                if session.bindings.unmarked_dirs {
                    unmarked.insert(index);
                }
                continue;
            }
            let on_page = preview
                && (index < complete::PREVIEW_ITEMS
                    || preview_word.as_ref().is_some_and(|typed| {
                        let name = word.trim_end_matches('/');
                        name == typed
                            || fold.is_some_and(|locale| {
                                crate::pattern::folded_prefix(name, typed, locale)
                                    == Some(name.len())
                            })
                    }));
            if !check_files && !on_page && Some(index) != directory_prefix {
                if preview {
                    deferred_files.resize(words_len, false);
                    deferred_files[index] = true;
                } else if word.ends_with('/') {
                    literal_slashes.insert(index);
                }
                continue;
            }
            mark_filename(
                session,
                word,
                home,
                index,
                &mut unmarked,
                &mut literal_slashes,
            );
        }
    }
    let nospace = options.contains(CompOption::Nospace) || words.len() == 1 && !unmarked.is_empty();
    Some(Generated {
        deferred_files,
        origins: Some(if options.contains(CompOption::Filenames) {
            complete::Origins::Uniform(complete::Origin::Path)
        } else if types.is_empty() {
            complete::Origins::Words
        } else {
            complete::Origins::Mixed(Box::new(types))
        }),
        unmarked,
        literal_slashes: if filenames || !extra_directories.is_empty() {
            complete::LiteralSlashes::Indices(literal_slashes)
        } else {
            complete::LiteralSlashes::All
        },
        source: complete::Source::Words(words),
        nosort: options.contains(CompOption::Nosort),
        fallback: false,
        filenames_fallback: false,
        // Bash callbacks may supply shell syntax, including their own trailing separator.
        noquote: options.contains(CompOption::Noquote)
            || (!filenames
                && !only_directories
                && (spec.function.is_some() || spec.command.is_some())),
        nospace,
    })
}

pub(crate) fn literal_home_prefix(raw: &str) -> bool {
    ["\\~", "'~", "\"~"].iter().any(|p| raw.starts_with(p))
        || raw
            .strip_prefix(['\\', '\''])
            .is_some_and(complete::starts_with_variable)
}

#[derive(Clone, Copy)]
pub(crate) struct HomeSpelling {
    // The accepted word's leading tilde prefix stays unquoted, so it expands.
    pub(crate) tilde: bool,
    // The accepted word keeps "$name/" where the shell expands it.
    pub(crate) variable: bool,
}

impl HomeSpelling {
    // Mirror ChoiceQuoting::spell. A copied variable remains live even when
    // a later single quote encloses the leaf. A tilde needs its slash outside.
    pub(crate) fn from_insertion(
        continued: Option<char>,
        tilde_prefix: bool,
        source_prefix: usize,
        noquote: bool,
        literal_tilde: bool,
    ) -> Self {
        let copied = source_prefix > 1;
        match continued {
            Some(q) => Self {
                tilde: tilde_prefix,
                variable: copied || q == '"' && noquote,
            },
            None => Self {
                tilde: noquote || source_prefix > 0 || !literal_tilde,
                variable: copied || noquote,
            },
        }
    }
}

// The directory a word's leading tilde prefix names, as the shell expands it:
// HOME, ~+, ~-, directory stack entries and named users. A repeated slash
// after the prefix stays below it. Only slashed words: see filename_is_dir.
pub(crate) fn tilde_word_path(session: &Session, word: &str) -> Option<std::path::PathBuf> {
    let (prefix, tail) = match word.split_once('/') {
        Some((prefix, tail)) => (prefix, Some(tail)),
        None => (word, None),
    };
    if !prefix.starts_with('~') || tail.is_none() {
        return None;
    }
    let home = crate::word::tilde_with(prefix, session, |name| {
        session
            .scalar_setting(name)
            .map(std::borrow::Cow::into_owned)
    });
    if home == prefix {
        return None;
    }
    Some(match tail {
        Some(tail) => format!("{home}/{tail}").into(),
        None => home.into(),
    })
}

// Classify the path the accepted word names.
fn filename_is_dir(session: &Session, word: &str, home: HomeSpelling) -> bool {
    if home.tilde && word.starts_with('~') {
        // As on main: a bare known user gains the slash that keeps its tilde
        // live on insertion, even with a missing home, as Bash expands it.
        // Other "~x" words stay literal; a bare "~" checks the literal path.
        if !word.contains('/') {
            if word.len() > 1 {
                return crate::word::named_home(&word[1..]).is_some();
            }
        } else if let Some(path) = tilde_word_path(session, word) {
            return path.is_dir();
        }
    }
    if home.variable
        && let Some(path) = complete::variable_path(word, session)
    {
        return path.is_dir();
    }
    Path::new(word).is_dir()
}

pub(crate) fn mark_filename(
    session: &Session,
    word: &mut String,
    home: HomeSpelling,
    index: usize,
    unmarked: &mut complete::MarkedRows,
    literal_slashes: &mut complete::MarkedRows,
) {
    let is_directory = filename_is_dir(session, word, home);
    if word.ends_with('/') {
        if !is_directory {
            literal_slashes.insert(index);
        }
    } else if is_directory {
        if session.bindings.unmarked_dirs {
            unmarked.insert(index);
        } else {
            word.push('/');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use complete::Tab::{Insert, List};

    fn invoke(session: &mut Session, name: &str, args: &[&str]) -> (u8, String) {
        let args = args
            .iter()
            .map(|arg| (*arg).to_string())
            .collect::<Vec<_>>();
        let builtin = CompBuiltin::from_name(name);
        let request = Request::parse(builtin, &args).unwrap();
        let mut out = Vec::new();
        let status = apply(request, builtin, session, 0, &mut out).unwrap();
        (status, String::from_utf8(out).unwrap())
    }

    #[test]
    fn literal_prefix_searches_only_match_complete_fields() {
        let source = "pre雪火山猫 target-targeted\r\x0b 雪火山猫A\t雪火山猫B\n".repeat(256);
        let list = WordList::new(format!("first-word {source}last-word"));
        for ifs in [crate::word::DEFAULT_IFS, "猫", ""] {
            for prefix in [
                "",
                "first",
                "last",
                "absent",
                "target",
                "arget",
                "雪火山猫",
                "target-",
                "猫 ",
                "猫A\t",
            ] {
                let expected =
                    WordList::literal_matches(&list.source, prefix, ifs).collect::<Vec<_>>();
                assert_eq!(
                    list.ordered_matches(prefix, ifs).collect::<Vec<_>>(),
                    expected
                );
                assert_eq!(
                    list.first_tab_matches(prefix, ifs).collect::<Vec<_>>(),
                    expected
                );
            }
        }
    }

    #[test]
    fn reused_word_index_sorts_full_words_and_collapses_duplicates() {
        let mut words = Vec::new();
        for i in (0..1300).rev() {
            words.push(format!("雪-common-{i}"));
        }
        words.extend(["a", "a\0", "a\0x", "雪-common-42", "é", "雪"].map(str::to_owned));
        let list = WordList::new(words.join(" "));
        let ifs = crate::word::DEFAULT_IFS;
        assert!(list.indexed("", ifs).is_none());
        let offsets = list.indexed("", ifs).unwrap();
        let ordered: Vec<_> = offsets
            .iter()
            .map(|&(start, len)| &list.source[start..start + len])
            .collect();
        words.sort_unstable();
        words.dedup();
        assert_eq!(ordered, words);
        assert_eq!(list.sorted_matches("", ifs), words);
        assert_eq!(list.sorted_matches("a", ifs), ["a", "a\0", "a\0x"]);
    }

    #[test]
    fn fixed_word_lists_read_current_ifs_and_keep_listing_order() {
        let mut session = Session::default();
        let words = "seat😀sea😀seat😀雪";
        invoke(&mut session, "complete", &["-W", words, "demo"]);
        session.assign("IFS", "😀");
        let line = "demo se";
        let first =
            complete::at(None, line, line.len(), &mut session, (Insert, 9), false, 0).unwrap();
        assert_eq!(first.replacement, "sea");
        assert!(first.choices.is_empty());
        let list = complete::at(None, line, line.len(), &mut session, (List, 9), false, 0).unwrap();
        assert_eq!(list.choices, ["sea", "seat"]);
        invoke(&mut session, "compopt", &["-o", "nosort", "demo"]);
        let list = complete::at(None, line, line.len(), &mut session, (List, 9), false, 0).unwrap();
        assert_eq!(list.choices, ["seat", "sea"]);
        invoke(&mut session, "compopt", &["+o", "nosort", "demo"]);
        session.assign("IFS", "");
        let list = complete::at(None, line, line.len(), &mut session, (List, 9), false, 0).unwrap();
        assert_eq!(list.choices, [words]);
        session.assign("IFS", " ");
        invoke(&mut session, "complete", &["-W", "same same", "demo"]);
        let line = "demo sa";
        assert_eq!(
            complete::at(None, line, line.len(), &mut session, (Insert, 9), false, 0)
                .unwrap()
                .replacement,
            "same "
        );
        assert_eq!(
            invoke(&mut session, "compgen", &["-W", "a a ab", "a"]).1,
            "a\na\nab\n"
        );
    }

    #[test]
    fn registered_specs_apply_on_tab_and_can_be_changed_and_removed() {
        let mut session = Session::default();
        invoke(
            &mut session,
            "complete",
            &["-W", "'two words' test", "demo", "sibling"],
        );
        let line = "printf x | demo tw";
        let c = complete::at(None, line, line.len(), &mut session, (Insert, 9), false, 0).unwrap();
        assert_eq!(&line[c.start..], "tw");
        assert_eq!(c.replacement, "two\\ words ");
        invoke(&mut session, "compopt", &["-o", "nospace", "demo"]);
        assert_eq!(
            complete::at(None, line, line.len(), &mut session, (Insert, 9), false, 0)
                .unwrap()
                .replacement,
            "two\\ words"
        );
        assert!(
            invoke(&mut session, "complete", &["-p", "demo"])
                .1
                .contains(" -o nospace ")
        );
        invoke(&mut session, "complete", &["-r", "demo"]);
        assert_eq!(
            complete::at(None, "sibling tw", 10, &mut session, (Insert, 9), false, 0)
                .unwrap()
                .replacement,
            "two\\ words "
        );
        assert!(for_tab(&mut session, Some("demo"), "tw", None, &mut List, 0).is_none());
    }

    #[test]
    fn function_completion_sees_input_and_restores_callback_variables() {
        let mut session = Session::default();
        let source = r#"choose() {
            COMPREPLY=("$1:${COMP_WORDS[1]}:$2:$3:${COMP_WORDS[3]}:$COMP_CWORD:$COMP_POINT")
            compopt -o nospace
        }"#;
        let program = crate::parser::parse(source).unwrap();
        crate::execute_program(&mut session, program, 0, false);
        session.assign("COMP_LINE", "saved");
        session.replace_array("COMPREPLY", vec!["saved".into()]);
        invoke(&mut session, "complete", &["-F", "choose", "demo"]);
        let line = "demo α be later";
        let cursor = line.find(" later").unwrap();
        let result = complete::at(None, line, cursor, &mut session, (List, 9), false, 0).unwrap();
        assert_eq!(result.choices, ["demo:α:be:α:later:2:9"]);
        assert!(!result.replacement.ends_with(' '));
        assert_eq!(session.get("COMP_LINE").as_deref(), Some("saved"));
        assert_eq!(session.array_values("COMPREPLY"), ["saved"]);
    }

    #[test]
    fn callback_keeps_order_and_restores_dense_and_sparse_replies() {
        for values in [
            "(zeta alpha zeta amber)",
            "([2]=zeta [6]=alpha [8]=zeta [9]=amber)",
        ] {
            let mut session = Session::default();
            let code = format!("COMPREPLY=(saved); choose() {{ COMPREPLY={values}; }}");
            crate::execute_program(&mut session, crate::parser::parse(&code).unwrap(), 0, false);
            invoke(
                &mut session,
                "complete",
                &["-o", "nosort", "-F", "choose", "demo"],
            );
            let result = complete::at(None, "demo ", 5, &mut session, (List, 9), false, 0).unwrap();
            assert_eq!(result.choices, ["zeta", "alpha", "amber"]);
            assert_eq!(session.array_values("COMPREPLY"), ["saved"]);
        }
    }

    #[test]
    fn a_default_function_can_install_a_command_spec_and_retry() {
        let mut session = Session::default();
        let loader = r#"load() { complete -W 'start stop' "$1"; return 124; }"#;
        crate::execute_program(
            &mut session,
            crate::parser::parse(loader).unwrap(),
            0,
            false,
        );
        invoke(&mut session, "complete", &["-D", "-F", "load"]);
        let line = "demo sta";
        let completion =
            complete::at(None, line, line.len(), &mut session, (Insert, 9), false, 0).unwrap();
        assert_eq!(completion.replacement, "start ");
        session.shopt.progcomp = false;
        assert!(for_tab(&mut session, Some("demo"), "sta", None, &mut List, 0).is_none());
    }

    #[test]
    fn loader_retries_only_after_a_new_registration_and_discards_the_old_reply() {
        let mut session = Session::default();
        let loader = r#"load() {
            if [[ -z $called ]]; then called=1; complete -F load "$1"; return 124; fi
            COMPREPLY=(foobar)
        }"#;
        crate::execute_program(
            &mut session,
            crate::parser::parse(loader).unwrap(),
            0,
            false,
        );
        invoke(&mut session, "complete", &["-D", "-F", "load"]);
        let line = "demo fo";
        let c = complete::at(None, line, line.len(), &mut session, (Insert, 9), false, 0).unwrap();
        assert_eq!(c.replacement, "foobar ");
        invoke(&mut session, "complete", &["-r", "-D"]);
        let unchanged = "load() { COMPREPLY=(discarded); return 124; }";
        crate::execute_program(
            &mut session,
            crate::parser::parse(unchanged).unwrap(),
            0,
            false,
        );
        assert!(for_tab(&mut session, Some("demo"), "discard", None, &mut List, 0).is_none());
    }

    #[test]
    fn wordlists_expand_at_completion_and_input_remains_data() {
        let mut session = Session::default();
        invoke(
            &mut session,
            "complete",
            &["-W", "\"$items\" $items ab;cd #hi /x*", "demo"],
        );
        session.assign("items", "two words");
        let complete::Source::Words(known) =
            for_tab(&mut session, Some("demo"), "", None, &mut List, 0)
                .unwrap()
                .source
        else {
            panic!("expected a word list")
        };
        assert_eq!(known, ["#hi", "/x*", "ab;cd", "two", "two words", "words"]);
        assert!(
            matches!(for_tab(&mut session, Some("demo"), "$(echo two)", None, &mut List, 0).unwrap().source,
                         complete::Source::Words(words) if words.is_empty())
        );
        assert_eq!(
            invoke(
                &mut session,
                "compgen",
                &["-W", "abc abc abd", "-X", "*d", "-P", "p", "--", "ab"]
            ),
            (0, "pabc\npabc\n".into())
        );
    }

    #[test]
    fn glob_action_and_generated_lists_preserve_their_own_matching_rules() {
        let mut session = Session::default();
        let glob = concat!(env!("CARGO_MANIFEST_DIR"), "/src/patter?.rs");
        let name = concat!(env!("CARGO_MANIFEST_DIR"), "/src/pattern.rs\n");
        assert_eq!(
            invoke(&mut session, "compgen", &["-G", glob, "different-prefix"]),
            (0, name.into())
        );
        assert_eq!(
            invoke(&mut session, "compgen", &["-G", "/absent/tonari/*.missing"]),
            (1, String::new())
        );
        assert_eq!(
            invoke(&mut session, "compgen", &["-A", "builtin", "comp"]).1,
            "compgen\ncomplete\ncompopt\n"
        );
    }
}
