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
    let ctx = Context::scan(line, line.len())?;
    let prefix = ctx.words.get(ctx.current)?;
    let raw = &line[ctx.start..];
    if prefix.is_empty() || raw.starts_with('#') || raw.starts_with('-') {
        return None;
    }
    let mut quote = Quoting::default();
    for c in raw.chars() {
        let active = matches!(quote, Quoting::Unquoted | Quoting::Double);
        let kind = quote.consume(c);
        if active && matches!(c, '$' | '`') || kind == WordChar::Unquoted && "*?[{}<>()".contains(c)
        {
            return None;
        }
    }
    if matches!(quote, Quoting::Escape | Quoting::DoubleEscape) {
        return None;
    }
    let command = ctx.words.first()?.as_str();
    let mode = if ctx.current == 0 {
        if prefix.contains('/') {
            Mode::Executable
        } else {
            Mode::Command
        }
    } else if matches!(command, "cd" | "pushd") {
        Mode::Directory
    } else {
        Mode::File
    };
    let (parent, leaf) = prefix
        .rfind('/')
        .map_or(("", prefix.as_str()), |i| prefix.split_at(i + 1));
    let tilde = raw.starts_with("~/");
    if raw.starts_with('~') && !tilde {
        return None;
    }
    let path = if tilde {
        let home = session.passive_setting("HOME")?;
        Path::new(home.as_ref()).join(parent[2..].trim_start_matches('/'))
    } else {
        Path::new(if parent.is_empty() { "." } else { parent }).to_owned()
    };
    let mut local = Vec::new();
    let mut search = None;
    if mode == Mode::Command {
        for name in session
            .aliases
            .names()
            .map(String::as_str)
            .filter(|_| session.reads_aliases())
            .chain(session.functions.names(prefix).map(String::as_str))
            .chain(crate::completion_spec::KEYWORDS.iter().copied())
            .chain(
                crate::execute::builtin_names()
                    .iter()
                    .copied()
                    .filter(|n| !session.disabled_builtins.contains(*n)),
            )
            .filter(|n| n.starts_with(prefix))
        {
            if name == prefix {
                return None;
            }
            local.push(name.to_owned());
        }
        let value = session.search_path(&[]);
        if !value.is_empty() || session.passive_setting("PATH").is_some() {
            search = Some(value.into_owned());
        }
    }
    let filter = if mode == Mode::File {
        "FIGNORE"
    } else {
        "EXECIGNORE"
    };
    let ignore = session
        .passive_setting(filter)
        .unwrap_or_default()
        .into_owned();
    let force = session.shopt.force_fignore;
    let extglob = session.shopt.glob.extglob;
    let locale = session.character_locale();
    let leaf = leaf.to_owned();
    let deadline = Instant::now() + Duration::from_millis(80);
    let found = crate::editor::probe::run(deadline, waiting, move || {
        let execignore = if matches!(mode, Mode::Command | Mode::Executable) {
            IgnoredExecutables::for_value(&ignore, extglob, locale)
        } else {
            IgnoredExecutables::default()
        };
        let mut ignored = Vec::new();
        let mut candidate = crate::execute::Candidate::new();
        let mut visited = 0usize;
        let mut inspect = |dir: &Path| {
            scan(dir, leaf.as_bytes(), &mut |raw, kind| {
                visited += 1;
                if visited.is_multiple_of(128) && Instant::now() >= deadline {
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
                let directory = mode != Mode::Command
                    && (kind == libc::DT_DIR
                        || matches!(kind, libc::DT_UNKNOWN | libc::DT_LNK)
                            && dir.join(name).is_dir());
                let executable_ok = || {
                    (!execignore.active() || !execignore.contains(&dir.join(name)))
                        && executable(&mut candidate, name, Some((dir, kind)))
                };
                let eligible = match mode {
                    Mode::Directory => directory,
                    Mode::File => true,
                    _ => {
                        directory || {
                            let mut check = executable_ok;
                            check()
                        }
                    }
                };
                if eligible {
                    let mut word = name.to_owned();
                    if directory {
                        word.push('/');
                    }
                    if mode == Mode::File
                        && !ignore.is_empty()
                        && ignore
                            .split(':')
                            .any(|s| !s.is_empty() && word.trim_end_matches('/').ends_with(s))
                    {
                        ignored.push(word);
                    } else {
                        local.push(word);
                    }
                }
                ControlFlow::Continue(())
            })
        };
        if mode == Mode::Command {
            if let Some(search) = search {
                for dir in crate::execute::search_directories(&search) {
                    if Instant::now() >= deadline || inspect(dir).is_break() {
                        return None;
                    }
                }
            }
        } else if inspect(&path).is_break() {
            return None;
        }
        if local.is_empty() && !force {
            local = ignored;
        }
        local.sort_unstable();
        local.into_iter().next()
    })?;
    if waiting() {
        return None;
    }
    let word = format!("{parent}{found}");
    // The editor can only append the new suffix. A quoted or escaped prefix
    // must retain its exact spelling. Close an open quote before acceptance.
    let mut spelling = ctx
        .completion(
            ctx.start,
            Common::new(word),
            Vec::new(),
            false,
            false,
            if tilde { 2 } else { 0 },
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
    if session.histexpand && matches!(quote, Quoting::Double) && suffix.contains('!') {
        return None;
    }
    (!suffix.is_empty()).then(|| suffix.to_owned())
}
