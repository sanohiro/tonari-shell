// Idle completion only extends literal text at the end of the draft. Shell
// callbacks, expansions and filename corrections belong to an explicit Tab.
use super::*;
use crate::execute::IgnoredExecutables;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    File,
    Directory,
    Executable,
    Command,
}

pub(crate) struct Hint {
    insertion: String,
    separator: bool,
    file: Option<FileHint>,
}

struct FileHint {
    dir: PathBuf,
    leaf: String,
    mode: Mode,
    stamp: Option<command_cache::Stamp>,
}

impl Hint {
    pub(crate) fn visible(&self) -> &str {
        &self.insertion[..self.insertion.len() - usize::from(self.separator)]
    }

    pub(crate) fn accept(self) -> String {
        self.insertion
    }

    pub(crate) fn after_typing(mut self, typed: &str) -> Option<Self> {
        let rest = self.visible().strip_prefix(typed)?;
        if rest.is_empty() {
            return None;
        }
        if let Some(file) = &mut self.file {
            // Quoted text no longer spells the name; look it up again.
            if typed.contains(['\\', '\'', '"', '/']) {
                return None;
            }
            file.leaf.push_str(typed);
        }
        self.insertion.drain(..typed.len());
        Some(self)
    }

    // The editor has echoed the edit. Reuse the hint only if an exact
    // candidate couldn't take precedence. A hit still needs a spelling
    // check by the scanner on case-insensitive volumes.
    pub(crate) fn recheck(&mut self, waiting: &dyn Fn() -> bool) -> bool {
        let Some(file) = self.file.take() else {
            return true;
        };
        if file.stamp.is_none() {
            return false;
        }
        self.file = crate::editor::probe::Worker::Inline.run(
            Instant::now() + Duration::from_millis(80),
            waiting,
            move |_| {
                let stamp = file.stamp.as_ref()?;
                if !stamp.can_cache()
                    || *stamp != command_cache::Stamp::new(&file.dir.metadata().ok()?)
                {
                    return None;
                }
                let path = file.dir.join(&file.leaf);
                let possible = match file.mode {
                    Mode::Directory => path.is_dir(),
                    Mode::Executable => crate::execute::check_executable(&path)
                        .unwrap_or_else(|e| e.raw_os_error() == Some(libc::EISDIR)),
                    _ => path.symlink_metadata().is_ok(),
                };
                (!possible).then_some(file)
            },
        );
        self.file.is_some()
    }
}

pub(crate) fn suffix(line: &str, session: &Session, waiting: &dyn Fn() -> bool) -> Option<Hint> {
    // A plain trailing separator starts an empty word, for which probe
    // never offers a suffix. Quoted or escaped whitespace needs the scanner.
    if line.ends_with([' ', '\t']) && line.len() <= 4096 && !line.contains(['\'', '"', '\\', '`']) {
        return None;
    }
    probe(
        line,
        session,
        waiting,
        None,
        Instant::now() + Duration::from_millis(80),
    )
}

// A nested command starts with fresh shell quoting. Resume the containing word
// at the closing delimiter, even when the nested command had unfinished quotes.
fn has_comment(line: &str) -> bool {
    let mut groups = Vec::new();
    visit_command_groups(line, |start, end, _| {
        if start < end {
            groups.push((start, end));
        }
    });
    groups.sort_unstable_by_key(|group| std::cmp::Reverse(group.0));
    let mut parents = Vec::new();
    let mut end = line.len();
    let mut syntax = WordSyntax::default();
    let mut boundary = true;
    for (i, c) in line.char_indices() {
        if i == end {
            (end, syntax, boundary) = parents.pop().unwrap();
        }
        if let Some((_, close)) = groups.pop_if(|group| group.0 == i) {
            parents.push((end, std::mem::take(&mut syntax), boundary));
            end = close;
            boundary = true;
        }
        let plain = syntax.consume(c, true) == WordChar::Unquoted;
        if plain && c == '#' && boundary {
            return true;
        }
        boundary = plain && " \t\n;|&()<>".contains(c);
    }
    false
}

fn probe(
    line: &str,
    session: &Session,
    waiting: &dyn Fn() -> bool,
    fallback: Option<(bool, usize, bool, bool)>,
    deadline: Instant,
) -> Option<Hint> {
    if line.len() > 4096 || line.contains('\n') || waiting() || Instant::now() >= deadline {
        return None;
    }
    let mut ctx = Context::scan(line, line.len())?;
    if session.shopt.interactive_comments && line.contains('#') && has_comment(line) {
        return None;
    }
    let redirect = ctx.redirect_filename();
    if let Some(start) = redirect.or(fallback.map(|(_, start, _, _)| start)) {
        ctx.start = start;
        ctx.words[ctx.current] = dequote(&line[start..]).into_owned();
    }
    let command_position = ctx.current == 0;
    let command = ctx.words.first()?.clone();
    let generator = if fallback.is_none() && redirect.is_none() && session.shopt.progcomp {
        let prefix = ctx.words.get(ctx.current)?;
        session
            .completions
            .inline_generator((!command_position).then_some(&command), prefix, session)
            .ok()?
    } else {
        None
    };
    let mut noquote = generator.as_ref().is_some_and(|g| g.noquote)
        || fallback.is_some_and(|(_, _, _, noquote)| noquote);
    let mut append_space = !generator.as_ref().is_some_and(|g| g.nospace)
        && !fallback.is_some_and(|(_, _, nospace, _)| nospace);
    let mut file_fallback = None;
    if let Some(g) = &generator {
        if g.fallback {
            file_fallback = Some(g.filenames_fallback);
        }
        let breaks = session.completion_breaks();
        let raw = &line[ctx.start..];
        if raw
            .chars()
            .any(|c| breaks.contains(c) && !matches!(c, '\'' | '"'))
        {
            let programmable = ctx.programmable(&breaks, session.shopt.hostcomplete);
            if programmable.start > ctx.start {
                ctx.start = programmable.start;
                ctx.words[ctx.current] = dequote(&line[ctx.start..]).into_owned();
            }
        }
    }
    let prefix = ctx.words.get(ctx.current)?;
    let raw = &line[ctx.start..];
    if prefix.is_empty() {
        return None;
    }
    let event = session
        .histexpand
        .then(|| {
            session
                .scalar_setting("histchars")
                .as_deref()
                .unwrap_or("!^#")
                .chars()
                .next()
        })
        .flatten();
    // Passive lookup blocks dynamic reads (including RANDOM via namerefs).
    if generator.is_none()
        && let Some(tail) = raw.strip_prefix('$').or_else(|| raw.strip_prefix("\"$"))
    {
        let quoted = raw.starts_with('"');
        let (braced, prefix) = tail.strip_prefix('{').map_or((false, tail), |p| (true, p));
        if !crate::parser::is_identifier(prefix) {
            return None;
        }
        let name = session.first_variable_hint(prefix, waiting)?;
        let mut suffix = name[prefix.len()..].to_owned();
        if braced {
            suffix.push('}');
        }
        if quoted {
            suffix.push('"');
        }
        if event.is_some_and(|c| raw.contains(c) || suffix.contains(c)) {
            return None;
        }
        if suffix.is_empty() {
            return None;
        }
        let directory = if let Some(value) = session.scalar_setting(&name) {
            let path = std::path::PathBuf::from(value.as_ref());
            crate::editor::probe::Worker::Inline
                .run(deadline, waiting, move |_| Some(path.is_dir()))?
        } else {
            false
        };
        if directory {
            suffix.push('/');
        }
        let separator = !directory && ctx.space_allowed(ctx.start);
        if separator {
            suffix.push(' ');
        }
        return Some(Hint {
            insertion: suffix,
            separator,
            file: None,
        });
    }
    let quote = literal_quote(raw, event)?;
    let mut source = generator.map(|g| (g.source, g.fallback, g.filenames_fallback));
    if let Some((
        Source::LiteralWords {
            source: words,
            keep_order,
        },
        fallback,
        files,
    )) = &source
    {
        if let Some(word) = words
            .inline_first(prefix, &session.ifs(), *keep_order, waiting)
            .ok()?
        {
            let mut common = Common::new(word);
            common.literal_slash = true;
            return spelling(&ctx, common, 0, quote, event, append_space, noquote);
        }
        if !fallback {
            return None;
        }
        if !files {
            noquote = false;
            append_space = true;
        }
        source = files.then_some((Source::Files, false, false));
    }
    let command_search = ctx.command_operand(session);
    let wrapped = command_search.is_some_and(|s| s.operand);
    let mode = match source.map(|s| s.0) {
        _ if redirect.is_some() || fallback.is_some_and(|(files, _, _, _)| files) => Mode::File,
        Some(Source::Directories) => Mode::Directory,
        Some(Source::Files) => Mode::File,
        _ if raw.starts_with('-') => return None,
        source
            if command_search.is_some()
                || command_position
                || matches!(source, Some(Source::Commands)) =>
        {
            if prefix.contains('/') {
                Mode::Executable
            } else {
                Mode::Command
            }
        }
        _ if matches!(command.as_str(), "cd" | "pushd") => Mode::Directory,
        _ => Mode::File,
    };
    let (parent, leaf) = prefix
        .rfind('/')
        .map_or(("", prefix.as_str()), |i| prefix.split_at(i + 1));
    let tilde = raw.starts_with("~/");
    if raw.starts_with('~') && !tilde {
        return None;
    }
    let path = if tilde {
        let home = session.scalar_setting("HOME")?;
        Path::new(if home.is_empty() { "/" } else { home.as_ref() })
            .join(parent[2..].trim_start_matches('/'))
    } else {
        Path::new(if parent.is_empty() { "." } else { parent }).to_owned()
    };
    let best = if mode == Mode::Command {
        local_command(
            session,
            prefix,
            !wrapped && prefix == raw,
            !wrapped,
            waiting,
        )
    } else {
        None
    };
    if best.as_deref() == Some(prefix) {
        return None;
    }
    let search = if mode == Mode::Command {
        let value = command_search.unwrap_or_default().path(session);
        (!value.is_empty() || session.scalar_setting("PATH").is_some()).then(|| value.into_owned())
    } else {
        None
    };
    let ignore = match mode {
        Mode::File => session.scalar_setting("FIGNORE"),
        Mode::Directory => None,
        _ => session.scalar_setting("EXECIGNORE"),
    }
    .unwrap_or_default()
    .into_owned();
    let exec_filter = (matches!(mode, Mode::Command | Mode::Executable) && !ignore.is_empty())
        .then(|| (session.shopt.glob.extglob, session.character_locale()));
    let lookup = Lookup {
        mode,
        hide_dotfiles: session.bindings.hide_dotfiles,
        path,
        search,
        best,
        ignore,
        leaf: leaf.to_owned(),
        display_parent: parent.to_owned(),
        force: session.shopt.force_fignore,
        exec_filter,
        unmark_dirs: session.bindings.unmarked_dirs,
        mark_links: session.bindings.mark_symlinked_dirs,
    };
    let worker = crate::editor::probe::Worker::Inline;
    let order = if mode == Mode::Command {
        None
    } else {
        crate::pattern::completion_order(session)
    };
    let mut file = (mode != Mode::Command).then(|| FileHint {
        dir: lookup.path.clone(),
        leaf: lookup.leaf.clone(),
        mode,
        stamp: None,
    });
    let found = if mode == Mode::File && lookup.ignore.is_empty() && lookup.hide_dotfiles {
        // Transfer ownership to the cancellable worker. No cache lock or live
        // directory descriptor survives a completed lookup in the editor.
        thread_local! { static FILE: std::cell::Cell<Option<FileMatch>> = const { std::cell::Cell::new(None) }; }
        let prior = FILE.take();
        worker
            .run(deadline, waiting, move |stop| {
                lookup.first_file(prior, order, stop)
            })
            .map(|(word, unmark, cached)| {
                if let Some(file) = &mut file {
                    file.stamp = cached.as_ref().map(|c| c.stamp.clone());
                }
                FILE.set(cached);
                (word, unmark)
            })
    } else {
        worker
            .run(deadline, waiting, move |stop| {
                let locale = order.and_then(crate::pattern::worker_locale);
                let guard = locale.as_ref().and_then(|locale| locale.enter());
                let mut stamp = if mode == Mode::Command {
                    None
                } else {
                    lookup
                        .path
                        .metadata()
                        .ok()
                        .map(|m| command_cache::Stamp::new(&m))
                };
                Some((lookup.first(stop, guard.is_some(), &mut stamp)?, stamp))
            })
            .map(|(found, stamp)| {
                if let Some(file) = &mut file {
                    file.stamp = stamp;
                }
                found
            })
    };
    let Some((found, unmark)) = found else {
        return file_fallback
            .filter(|files| !(mode == Mode::File && *files))
            .and_then(|files| {
                probe(
                    line,
                    session,
                    waiting,
                    Some((files, ctx.start, files && !append_space, files && noquote)),
                    deadline,
                )
            });
    };
    if waiting() {
        return None;
    }
    if mode == Mode::Command
        && !wrapped
        && prefix == raw
        && session.reads_aliases()
        && session.aliases.get(&found).is_some()
    {
        // Quoting suppresses alias expansion. Insert its literal name only if
        // the parser can see the same unquoted command after acceptance.
        return (found
            .chars()
            .all(|c| c.is_alphanumeric() || "._-+:,%^@".contains(c))
            && !event.is_some_and(|c| found.contains(c)))
        .then(|| {
            let mut insertion = found[prefix.len()..].to_owned();
            let separator = append_space && ctx.space_allowed(ctx.start);
            if separator {
                insertion.push(' ');
            }
            Hint {
                insertion,
                separator,
                file: None,
            }
        });
    }
    let mut common = Common::new(format!("{parent}{found}"));
    common.unmark_dirs = unmark;
    let mut hint = spelling(
        &ctx,
        common,
        if tilde { 2 } else { 0 },
        quote,
        event,
        append_space,
        noquote,
    )?;
    hint.file = file;
    Some(hint)
}

pub(crate) fn checks_operands(command: &str) -> bool {
    matches!(command, "cd" | "pushd" | "cat" | "ls" | "less")
}

// Share the literal-path checks with history validation. Stop at a shell
// operator and bound the number of metadata requests per idle frame.
pub(crate) fn operands(
    line: &str,
    session: &Session,
) -> Vec<(std::ops::Range<usize>, PathBuf, bool)> {
    let mut result = Vec::new();
    let Some((command, _)) = line.split_once([' ', '\t']) else {
        return result;
    };
    if !checks_operands(command) {
        return result;
    }
    let mut syntax = Quoting::default();
    let mut start = command.len();
    for (pos, c) in line
        .char_indices()
        .skip(command.len())
        .chain(std::iter::once((line.len(), ' ')))
    {
        if syntax.consume(c) != WordChar::Unquoted {
            continue;
        }
        if c == '#' && pos == start {
            break;
        }
        if !" \t\n;|&<>".contains(c) {
            continue;
        }
        if pos > start
            && let Some((path, dir)) =
                required_path(&format!("{command} {}", &line[start..pos]), session)
        {
            result.push((start..pos, path, dir));
            if result.len() >= 16 {
                break;
            }
        }
        if !matches!(c, ' ' | '\t') {
            break;
        }
        start = pos + 1;
    }
    result
}

// A recorded input operand is only useful if it still exists in this cwd.
// Only inspect simple literal operands of commands with known path semantics.
pub(crate) fn required_path(line: &str, session: &Session) -> Option<(PathBuf, bool)> {
    let (command, raw) = line.split_once([' ', '\t'])?;
    let directory = matches!(command, "cd" | "pushd");
    if !directory && !matches!(command, "cat" | "ls" | "less")
        || session.functions.contains_key(command)
        || session.reads_aliases() && session.aliases.get(command).is_some()
        || directory
            && (session.disabled_builtins.contains(command)
                || session
                    .scalar_setting("CDPATH")
                    .is_some_and(|p| !p.is_empty())
                || session.shopt.cdable_vars)
    {
        return None;
    }
    let raw = raw.trim_start_matches([' ', '\t']);
    let trimmed = raw.trim_end_matches([' ', '\t']);
    let raw = if trimmed.ends_with('\\') {
        raw
    } else {
        trimmed
    };
    let quote = literal_quote(raw, None)?;
    if !matches!(quote, Quoting::Unquoted) || raw.starts_with(['-', '~', '#']) {
        return None;
    }
    let mut syntax = Quoting::default();
    if raw
        .chars()
        .any(|c| syntax.consume(c) == WordChar::Unquoted && (" \t\n;|&".contains(c)))
    {
        return None;
    }
    let path = dequote(raw);
    (!path.is_empty() && !path.starts_with('-')).then(|| (PathBuf::from(path.as_ref()), directory))
}

fn literal_quote(raw: &str, event: Option<char>) -> Option<Quoting> {
    let mut quote = Quoting::default();
    for c in raw.chars() {
        let active = matches!(quote, Quoting::Unquoted | Quoting::Double);
        let kind = quote.consume(c);
        if active && (matches!(c, '$' | '`') || Some(c) == event)
            || kind == WordChar::Unquoted && "*?[{}<>()".contains(c)
        {
            return None;
        }
    }
    if matches!(quote, Quoting::Escape | Quoting::DoubleEscape) {
        return None;
    }
    Some(quote)
}

fn local_command(
    session: &Session,
    prefix: &str,
    unquoted: bool,
    functions: bool,
    waiting: &dyn Fn() -> bool,
) -> Option<String> {
    let alias = if session.reads_aliases() && unquoted {
        session.aliases.first_with_prefix(prefix)
    } else {
        None
    };
    alias
        .into_iter()
        .chain(
            functions
                .then(|| session.functions.first_hint(prefix, waiting))
                .flatten(),
        )
        .chain(
            crate::completion_spec::KEYWORDS
                .iter()
                .copied()
                .filter(|_| unquoted),
        )
        .chain(
            crate::execute::builtin_names()
                .iter()
                .copied()
                .filter(|n| !session.disabled_builtins.contains(*n)),
        )
        .filter(|name| name.starts_with(prefix))
        .min()
        .map(str::to_owned)
}

struct Lookup {
    hide_dotfiles: bool,
    mode: Mode,
    path: PathBuf,
    search: Option<std::ffi::OsString>,
    best: Option<String>,
    ignore: String,
    leaf: String,
    display_parent: String,
    force: bool,
    unmark_dirs: bool,
    mark_links: bool,
    exec_filter: Option<(bool, crate::session::CharacterLocale)>,
}

struct FileMatch {
    order: Option<(String, String)>,
    // Set when the C library compared parent-prefixed spellings.
    parent: Option<String>,
    stamp: command_cache::Stamp,
    prefix: String,
    name: String,
    kind: u8,
}

fn visible_name(name: &str, leaf: &str, hide: bool) -> bool {
    (!hide || !name.starts_with('.') || leaf.starts_with('.'))
        && (!matches!(name, "." | "..") || name == leaf)
        && !name.chars().any(char::is_control)
}

// Compare the same spelling shown by Tab, including the directory slash.
// The fast table orders basenames as their full paths. The C library may not:
// a name it cannot convert makes it compare the whole string by bytes.
fn prefer_file(
    best: &mut String,
    scratch: &mut String,
    name: &str,
    directory: bool,
    fast: Option<&crate::pattern::FastCollation>,
    // None selects byte order.
    parent: Option<&str>,
) -> bool {
    scratch.clear();
    scratch.push_str(name);
    if directory {
        scratch.push('/');
    }
    if !best.is_empty() {
        let order = match parent {
            None => best.as_str().cmp(scratch.as_str()),
            Some(parent) if fast.is_none() && !parent.is_empty() => {
                let mut left = format!("{parent}{best}");
                let mut right = format!("{parent}{scratch}");
                crate::pattern::collated_order(&mut left, &mut right, None)
            }
            Some(_) => crate::pattern::collated_order(best, scratch, fast),
        };
        if order.is_le() {
            return false;
        }
    }
    std::mem::swap(best, scratch);
    true
}

impl Lookup {
    fn first_file(
        self,
        prior: Option<FileMatch>,
        order: Option<(String, String)>,
        stop: &dyn Fn() -> bool,
    ) -> Option<(String, bool, Option<FileMatch>)> {
        use std::os::unix::fs::OpenOptionsExt;
        let dir = fs::File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY)
            .open(&self.path)
            .ok()?;
        let stamp = command_cache::Stamp::new(&dir.metadata().ok()?);
        // Without the ASCII table the parent's spelling takes part in the order
        // (FileMatch::parent). A directory slash or locale rule can place
        // the exact name after a longer one. Rescan to confirm its spelling.
        let prior = prior.filter(|p| {
            p.order == order
                && p.stamp == stamp
                && p.parent
                    .as_ref()
                    .is_none_or(|parent| *parent == self.display_parent)
                && self.leaf.starts_with(&p.prefix)
                && p.name.starts_with(&self.leaf)
                && (p.name == self.leaf
                    || self.leaf.is_empty()
                    || self.path.join(&self.leaf).symlink_metadata().is_err())
        });
        // A link target may change without touching this directory. Even
        // a losing link can outrank the winner when its slash disappears.
        let mut followed_link = false;
        let cached = if let Some(prior) = prior {
            prior
        } else {
            let locale = order.clone().and_then(crate::pattern::worker_locale);
            let guard = locale.as_ref().and_then(|locale| locale.enter());
            let fast = guard
                .is_some()
                .then(crate::pattern::thread_collation)
                .flatten();
            let mut name = String::new();
            let mut scratch = String::new();
            let mut kind = libc::DT_UNKNOWN;
            let mut visited = 0usize;
            let scanned = crate::pattern::directory::scan_checked(
                dir,
                self.leaf.as_bytes(),
                &mut |raw, entry_kind| {
                    visited += 1;
                    if visited.is_multiple_of(128) && stop() {
                        return ControlFlow::Break(());
                    }
                    let Some(value) = raw.and_then(|s| s.to_str().ok()) else {
                        return ControlFlow::Continue(());
                    };
                    if !visible_name(value, &self.leaf, self.hide_dotfiles) {
                        return ControlFlow::Continue(());
                    }
                    if value == self.leaf {
                        name.clear();
                        name.push_str(value);
                        kind = entry_kind;
                        return ControlFlow::Break(());
                    }
                    if guard.is_none() && !name.is_empty() && name.as_str() <= value
                        || matches!(entry_kind, libc::DT_LNK | libc::DT_UNKNOWN)
                            && outside_page(&name, value, fast.as_deref())
                    {
                        return ControlFlow::Continue(());
                    }
                    followed_link |= matches!(entry_kind, libc::DT_UNKNOWN | libc::DT_LNK);
                    let directory = entry_kind == libc::DT_DIR
                        || matches!(entry_kind, libc::DT_UNKNOWN | libc::DT_LNK)
                            && self.path.join(value).is_dir();
                    if !prefer_file(
                        &mut name,
                        &mut scratch,
                        value,
                        directory,
                        fast.as_deref(),
                        guard.as_ref().map(|_| self.display_parent.as_str()),
                    ) {
                        return ControlFlow::Continue(());
                    }
                    kind = entry_kind;
                    ControlFlow::Continue(())
                },
            )?;
            if name.is_empty() || scanned.is_break() && name != self.leaf {
                return None;
            }
            if name.ends_with('/') {
                name.pop();
            }
            FileMatch {
                order,
                parent: (guard.is_some() && fast.is_none()).then(|| self.display_parent.clone()),
                stamp,
                prefix: self.leaf.clone(),
                name,
                kind,
            }
        };
        let mut name = cached.name.clone();
        let path = self.path.join(&name);
        let dir = cached.kind == libc::DT_DIR
            || matches!(cached.kind, libc::DT_LNK | libc::DT_UNKNOWN) && path.is_dir();
        let unmark =
            dir && (self.unmark_dirs || !self.mark_links && name != self.leaf && path.is_symlink());
        if dir {
            name.push('/');
        }
        let cacheable = !followed_link
            && !matches!(cached.kind, libc::DT_UNKNOWN | libc::DT_LNK)
            && cached.stamp.can_cache();
        Some((name, unmark, cacheable.then_some(cached)))
    }

    fn first(
        self,
        stop: &dyn Fn() -> bool,
        collate: bool,
        stamp: &mut Option<command_cache::Stamp>,
    ) -> Option<(String, bool)> {
        let Self {
            mode,
            hide_dotfiles,
            path,
            search,
            mut best,
            ignore,
            leaf,
            display_parent,
            force,
            exec_filter,
            unmark_dirs,
            mark_links,
        } = self;
        let execignore = if let Some((extglob, locale)) = exec_filter {
            IgnoredExecutables::for_value(&ignore, extglob, locale)
        } else {
            IgnoredExecutables::default()
        };
        let suffixes: Vec<_> = if mode == Mode::File {
            ignore.split(':').filter(|s| !s.is_empty()).collect()
        } else {
            Vec::new()
        };
        let mut ignored: Option<String> = None;
        let mut candidate = crate::execute::Candidate::new();
        let mut visited = 0usize;
        let mut checked_fd = false;
        let mut scratch = String::new();
        let fast = collate.then(crate::pattern::thread_collation).flatten();
        let mut inspect = |dir: &Path, cached: bool| {
            let mut visit = |raw: Option<&std::ffi::CStr>, kind| {
                visited += 1;
                if visited.is_multiple_of(128) && stop() {
                    return ControlFlow::Break(());
                }
                let Some(name) = raw.and_then(|n| n.to_str().ok()) else {
                    return ControlFlow::Continue(());
                };
                if !visible_name(name, &leaf, hide_dotfiles) {
                    return ControlFlow::Continue(());
                }
                let slot = if suffixes
                    .iter()
                    .any(|s| ignored_suffix(&display_parent, name, s))
                {
                    if force || best.is_some() {
                        return ControlFlow::Continue(());
                    }
                    &mut ignored
                } else {
                    &mut best
                };
                // Compare before checking execute permission or following a symlink.
                // The exact leaf wins even when its display mark is a slash.
                if slot.as_ref().is_some_and(|old| {
                    old.trim_end_matches('/') == leaf
                        || (!collate && name != leaf && old.as_str() <= name)
                }) {
                    return ControlFlow::Continue(());
                }
                if matches!(kind, libc::DT_UNKNOWN | libc::DT_LNK) {
                    *stamp = None;
                }
                let directory = mode != Mode::Command
                    && (kind == libc::DT_DIR
                        || matches!(kind, libc::DT_UNKNOWN | libc::DT_LNK)
                            && dir.join(name).is_dir());
                let eligible = match mode {
                    Mode::Directory => directory,
                    Mode::File => true,
                    _ => {
                        directory
                            || ((!execignore.active() || !execignore.contains(&dir.join(name)))
                                && executable(&mut candidate, name, Some((dir, kind))))
                    }
                };
                if eligible {
                    let word = slot.get_or_insert_with(String::new);
                    if mode != Mode::Command && name != leaf {
                        prefer_file(
                            word,
                            &mut scratch,
                            name,
                            directory,
                            fast.as_deref(),
                            collate.then_some(&display_parent),
                        );
                        return ControlFlow::Continue(());
                    }
                    word.clear();
                    word.push_str(name);
                    if directory {
                        word.push('/');
                    }
                }
                ControlFlow::Continue(())
            };
            // PATH listings are shared with Tab completion. Each typed command
            // word would otherwise read every PATH directory again.
            if cached {
                super::command_cache::scan(
                    dir,
                    leaf.as_bytes(),
                    &mut checked_fd,
                    false,
                    false,
                    &mut visit,
                )
            } else {
                scan(dir, leaf.as_bytes(), &mut visit)
            }
        };
        if mode == Mode::Command {
            if let Some(search) = search {
                for (i, dir) in crate::execute::search_directories(&search).enumerate() {
                    let cached = i < super::command_cache::MAX_DIRECTORIES;
                    if stop() || inspect(dir, cached).is_break() {
                        return None;
                    }
                }
            }
        } else if inspect(&path, false).is_break() {
            return None;
        }
        let found = best.or(ignored)?;
        let unmark = found.strip_suffix('/').is_some_and(|name| {
            unmark_dirs || (!mark_links && name != leaf && path.join(name).is_symlink())
        });
        Some((found, unmark))
    }
}

fn spelling(
    ctx: &Context<'_>,
    common: Common,
    source_prefix: usize,
    mut quote: Quoting,
    event: Option<char>,
    append_space: bool,
    noquote: bool,
) -> Option<Hint> {
    // Explicit Tab may insert shell syntax. The passive hint promises literal argv.
    if noquote && !common.text.chars().all(literal_completion_char) {
        return None;
    }
    let raw = &ctx.line[ctx.start..];
    // The editor can only append the new suffix. A quoted or escaped prefix
    // must retain its exact spelling. Close an open quote before acceptance.
    let directory = common.text.ends_with('/') && !common.literal_slash;
    let completion = ctx.completion(
        ctx.start,
        common,
        Vec::new(),
        false,
        append_space,
        (source_prefix, false),
    );
    let separator = completion.append_space && !directory;
    let mut spelling = completion.replacement;
    let mut rest = Quoting::default();
    for c in spelling.chars() {
        rest.consume(c);
    }
    match rest {
        Quoting::Single => spelling.push('\''),
        Quoting::Double => spelling.push('"'),
        _ => {}
    }
    let suffix = spelling.strip_prefix(raw)?;
    if suffix.len() <= usize::from(separator) {
        return None;
    }
    let literal = &suffix[..suffix.len() - usize::from(separator)];
    let Some(event) = event.filter(|&c| literal.contains(c)) else {
        return Some(Hint {
            insertion: suffix.to_owned(),
            separator,
            file: None,
        });
    };
    // Protect the appended text even when the user picked a custom history
    // event character. Inside double quotes, escape the event outside the quote.
    if noquote {
        return None;
    }
    let mut protected = String::new();
    for c in literal.chars() {
        if c == event {
            if matches!(c, '\'' | '"' | '\\') {
                return None;
            }
            match quote {
                Quoting::Unquoted => protected.push('\\'),
                Quoting::Double => {
                    protected.push_str("\"\\");
                    protected.push(c);
                    protected.push('"');
                    continue;
                }
                _ => {}
            }
        }
        quote.consume(c);
        protected.push(c);
    }
    if separator {
        protected.push(' ');
    }
    Some(Hint {
        insertion: protected,
        separator,
        file: None,
    })
}
