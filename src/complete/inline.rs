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

pub(crate) fn suffix(line: &str, session: &Session, waiting: &impl Fn() -> bool) -> Option<String> {
    if line.len() > 4096 || line.contains('\n') || waiting() {
        return None;
    }
    if session.shopt.interactive_comments && line.contains('#') {
        let mut syntax = WordSyntax::default();
        let mut boundary = true;
        for c in line.chars() {
            let plain = syntax.consume(c, true) == WordChar::Unquoted;
            if boundary && plain && c == '#' {
                return None;
            }
            boundary = plain && (c.is_whitespace() || ";|&()<>".contains(c));
        }
    }
    let ctx = Context::scan(line, line.len())?;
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
    let quote = literal_quote(raw, event)?;
    let command = ctx.words.first()?.as_str();
    let command_position = ctx.current == 0;
    let generated = session
        .shopt
        .progcomp
        .then(|| {
            session
                .completions
                .inline_generator((!command_position).then_some(command), prefix)
        })
        .flatten();
    let mode = match generated.map(|g| g.source) {
        Some(Source::LiteralWords { source, keep_order }) => {
            let word = source.inline_first(prefix, &session.ifs(), keep_order, waiting)?;
            return spelling(&ctx, word, 0, quote, event);
        }
        Some(Source::Directories) => Mode::Directory,
        Some(Source::Files) => Mode::File,
        _ if raw.starts_with('-') => return None,
        source if command_position || matches!(source, Some(Source::Commands)) => {
            if prefix.contains('/') {
                Mode::Executable
            } else {
                Mode::Command
            }
        }
        _ if matches!(command, "cd" | "pushd") => Mode::Directory,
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
        local_command(session, prefix, prefix == raw, waiting)
    } else {
        None
    };
    if best.as_deref() == Some(prefix) {
        return None;
    }
    let search = if mode == Mode::Command {
        let value = session.search_path(&[]);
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
        path,
        search,
        best,
        ignore,
        leaf: leaf.to_owned(),
        display_parent: parent.to_owned(),
        force: session.shopt.force_fignore,
        exec_filter,
    };
    let deadline = Instant::now() + Duration::from_millis(80);
    thread_local! { static WORKER: crate::editor::probe::Worker = Default::default(); }
    let found =
        WORKER.with(|worker| worker.run(deadline, waiting, move |stop| lookup.first(stop)))?;
    if waiting() {
        return None;
    }
    spelling(
        &ctx,
        format!("{parent}{found}"),
        if tilde { 2 } else { 0 },
        quote,
        event,
    )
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
    waiting: &impl Fn() -> bool,
) -> Option<String> {
    let alias = if session.reads_aliases() && unquoted {
        session.aliases.first_with_prefix(prefix)
    } else {
        None
    };
    alias
        .into_iter()
        .chain(session.functions.first_hint(prefix, waiting))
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
    mode: Mode,
    path: PathBuf,
    search: Option<std::ffi::OsString>,
    best: Option<String>,
    ignore: String,
    leaf: String,
    display_parent: String,
    force: bool,
    exec_filter: Option<(bool, crate::session::CharacterLocale)>,
}

impl Lookup {
    fn first(self, stop: &dyn Fn() -> bool) -> Option<String> {
        let Self {
            mode,
            path,
            search,
            mut best,
            ignore,
            leaf,
            display_parent,
            force,
            exec_filter,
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
        let mut inspect = |dir: &Path| {
            scan(dir, leaf.as_bytes(), &mut |raw, kind| {
                visited += 1;
                if visited.is_multiple_of(128) && stop() {
                    return ControlFlow::Break(());
                }
                let Some(name) = raw.and_then(|n| n.to_str().ok()) else {
                    return ControlFlow::Continue(());
                };
                if name.starts_with('.') && !leaf.starts_with('.')
                    || matches!(name, "." | "..") && name != leaf
                    || name.chars().any(char::is_control)
                {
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
                if slot
                    .as_ref()
                    .is_some_and(|old| old.trim_end_matches('/') <= name)
                {
                    return ControlFlow::Continue(());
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
                    word.clear();
                    word.push_str(name);
                    if directory {
                        word.push('/');
                    }
                }
                ControlFlow::Continue(())
            })
        };
        if mode == Mode::Command {
            if let Some(search) = search {
                for dir in crate::execute::search_directories(&search) {
                    if stop() || inspect(dir).is_break() {
                        return None;
                    }
                }
            }
        } else if inspect(&path).is_break() {
            return None;
        }
        best.or(ignored)
    }
}

fn spelling(
    ctx: &Context<'_>,
    word: String,
    source_prefix: usize,
    mut quote: Quoting,
    event: Option<char>,
) -> Option<String> {
    let raw = &ctx.line[ctx.start..];
    // The editor can only append the new suffix. A quoted or escaped prefix
    // must retain its exact spelling. Close an open quote before acceptance.
    let mut spelling = ctx
        .completion(
            ctx.start,
            Common::new(word),
            Vec::new(),
            false,
            false,
            source_prefix,
        )
        .replacement;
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
    if suffix.is_empty() {
        return None;
    }
    let Some(event) = event.filter(|&c| suffix.contains(c)) else {
        return Some(suffix.to_owned());
    };
    // Protect the appended text even when the user picked a custom history
    // event character. Inside double quotes, escape the event outside the quote.
    let mut protected = String::new();
    for c in suffix.chars() {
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
    Some(protected)
}
