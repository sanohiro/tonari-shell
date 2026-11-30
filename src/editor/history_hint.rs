use crate::Session;

#[derive(Default)]
pub(super) struct HistoryCheck {
    checked: std::collections::VecDeque<(String, bool)>,
}

impl HistoryCheck {
    // Most history rows are free text. Only a known failed lookup or a simple
    // file-consuming command needs verification before it is painted.
    pub(super) fn cached(&self, text: &str, suffix: &str, missing: Option<&str>) -> Option<bool> {
        if suffix.is_empty() {
            return Some(true);
        }
        let command_text = text.trim_start_matches([' ', '\t']);
        let tail = if command_text.is_empty() {
            suffix.trim_start_matches([' ', '\t'])
        } else {
            suffix
        };
        let split = command_text.find([' ', '\t']);
        let possible = |cmd: &str| {
            split.map_or_else(
                || {
                    cmd.strip_prefix(command_text).is_some_and(|end| {
                        tail.strip_prefix(end)
                            .is_some_and(|tail| tail.is_empty() || tail.starts_with([' ', '\t']))
                    })
                },
                |i| &command_text[..i] == cmd,
            )
        };
        if !["cd", "pushd", "cat", "ls", "less"]
            .into_iter()
            .any(possible)
            && !missing.is_some_and(possible)
        {
            return Some(true);
        }
        self.checked
            .iter()
            .rev()
            .find_map(|(line, ok)| (line.strip_prefix(text) == Some(suffix)).then_some(*ok))
    }

    pub(super) fn select<'a>(
        &mut self,
        history: &'a mut super::History,
        session: &'a Session,
        view: &mut super::View,
        text: &str,
        waiting: &impl Fn() -> bool,
    ) -> Option<&'a str> {
        let missing = history.last_missing.clone();
        let hint = match history.suggestion(session.history.as_deref(), text, true, || !waiting()) {
            Some(hint) => hint,
            None => history.older_suggestion(session, view, text, waiting)?,
        };
        let mut acceptable = |s: &str| self.allows(text, s, session, missing.as_deref(), waiting);
        if !acceptable(hint) {
            history.earlier_usable_hint(session, *view, text, acceptable, waiting);
        }
        history
            .displayed(session.history_lines())?
            .strip_prefix(text)
    }

    pub(super) fn allows(
        &mut self,
        text: &str,
        suffix: &str,
        session: &Session,
        missing: Option<&str>,
        waiting: &impl Fn() -> bool,
    ) -> bool {
        if let Some(ok) = self.cached(text, suffix, missing) {
            return ok;
        }
        if text.len().saturating_add(suffix.len()) > 4096 {
            return true;
        }
        let line = format!("{text}{suffix}");
        let checked = verify_literal(&line, missing, session, waiting);
        if let Some(ok) = checked {
            if self.checked.len() == 8 {
                self.checked.pop_front();
            }
            self.checked.push_back((line, ok));
        }
        checked.unwrap_or(false)
    }
}

pub(super) fn verify_literal(
    line: &str,
    missing: Option<&str>,
    session: &Session,
    waiting: &impl Fn() -> bool,
) -> Option<bool> {
    let line = line.trim_start_matches([' ', '\t']);
    let command = line.split([' ', '\t']).next().unwrap_or("");
    let retry = Some(command) == missing
        && !(session.functions.contains_key(command)
            || session.reads_aliases() && session.aliases.get(command).is_some()
            || crate::execute::builtin_names().contains(&command)
                && !session.disabled_builtins.contains(command));
    let (operand, search) = session.passive_lookup(|| {
        (
            crate::complete::inline::required_path(line, session),
            retry.then(|| {
                let path = session.search_path(&[]);
                let available = !path.is_empty() || session.scalar_setting("PATH").is_some();
                let cached = session.hashes.correction_paths(command);
                let search =
                    available && (cached.is_none() || session.posix || session.shopt.checkhash);
                let patterns = session
                    .scalar_setting("EXECIGNORE")
                    .unwrap_or_default()
                    .into_owned();
                let locale = (!patterns.is_empty()).then(|| session.character_locale());
                (
                    cached.unwrap_or_default(),
                    search.then(|| path.into_owned()),
                    patterns,
                    session.shopt.glob.extglob,
                    locale,
                )
            }),
        )
    })?;
    if operand.is_none() && search.is_none() {
        Some(true)
    } else {
        let command = command.to_owned();
        thread_local! { static WORKER: super::probe::Worker = Default::default(); }
        WORKER.with(|worker| {
            worker.run(
                std::time::Instant::now() + std::time::Duration::from_millis(20),
                waiting,
                move |stop| {
                    if let Some((cached, path, patterns, extglob, locale)) = search {
                        if cached.iter().any(|p| crate::execute::executable(p)) {
                            return Some(true);
                        }
                        if let Some(path) = path {
                            let ignore = locale.map(|l| {
                                crate::execute::IgnoredExecutables::for_value(&patterns, extglob, l)
                            });
                            for dir in crate::execute::search_directories(&path) {
                                if stop() {
                                    return None;
                                }
                                let candidate = dir.join(&command);
                                if !ignore.as_ref().is_some_and(|g| g.contains(&candidate))
                                    && crate::execute::executable(&candidate)
                                {
                                    return Some(true);
                                }
                            }
                        }
                        return Some(false);
                    }
                    let (path, directory) = operand?;
                    Some(match path.metadata() {
                        Ok(meta) => !directory || meta.is_dir(),
                        Err(error) => !matches!(
                            error.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                        ),
                    })
                },
            )
        })
    }
}
