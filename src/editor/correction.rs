// A lookup miss belongs to the submitted command only. Prompt hooks, traps,
// nested evaluations and programs which return 127 cannot arm the next hint.
use crate::{Session, parser};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Clone)]
pub(crate) struct Watch {
    source: Rc<str>,
    name: Range<usize>,
    pub(crate) missed: bool,
}

impl Watch {
    pub(crate) fn submitted(program: &[parser::Statement], line: &str) -> Option<Self> {
        let [statement] = program else { return None };
        let stage = statement.single_stage()?;
        if statement.negated
            || stage.compound.is_some()
            || !stage.redirects.is_empty()
            || !stage.assignments.is_empty()
            || !stage.words.iter().all(|w| w.as_literal().is_some())
        {
            return None;
        }
        let name = stage.words.first()?.as_literal()?;
        let source = statement.location.full_source();
        let raw = line.strip_suffix('\n').unwrap_or(line);
        let command = raw.trim_start_matches([' ', '\t']);
        if raw.contains('\n')
            || source.as_ref().trim_end_matches('\n') != raw
            || statement.location.text() != command.trim_end_matches([' ', '\t'])
            || name.len() > 255
            || name.chars().count() < 2
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || "-_.+".contains(c))
            || !command.strip_prefix(name)?.starts_with([' ', '\t']) && command != name
        {
            return None;
        }
        let start = raw.len() - command.len();
        Some(Self {
            source: source.clone(),
            name: start..start + name.len(),
            missed: false,
        })
    }

    pub(crate) fn name(&self) -> &str {
        &self.source[self.name.clone()]
    }

    pub(crate) fn matches(&self, session: &Session, name: &str) -> bool {
        self.source[self.name.clone()] == *name
            && !session.traps.in_action()
            && session
                .current_command
                .as_ref()
                .is_some_and(|loc| Rc::ptr_eq(loc.full_source(), &self.source))
    }

    pub(super) fn suggestion(
        &self,
        session: &Session,
        waiting: impl Fn() -> bool,
    ) -> Option<String> {
        let name = &self.source[self.name.clone()];
        let deadline = Instant::now() + Duration::from_millis(16);
        let path = session.search_path(&[]);
        let ignore = crate::execute::IgnoredExecutables::new(session);
        let mut local = None;
        let mut lookups = Vec::new();
        let verify = session.posix || session.shopt.checkhash;
        for ((start, a), (mid, b)) in name.char_indices().zip(name.char_indices().skip(1)) {
            if waiting() || Instant::now() >= deadline {
                return None;
            }
            if a == b {
                continue;
            }
            let mut swap = name.to_owned();
            swap.replace_range(start..mid + b.len_utf8(), &format!("{b}{a}"));
            if parser::reserved(&swap) {
                continue;
            }
            if session.reads_aliases() && session.aliases.get(&swap).is_some()
                || session.functions.contains_key(&swap)
                || !session.disabled_builtins.contains(&swap)
                    && crate::execute::builtin_names().contains(&swap.as_str())
            {
                if local.replace(swap).is_some() {
                    return None;
                }
                continue;
            }
            let (cached, search) = session.hashes.correction_entry(&swap, verify, session);
            let mut paths = Vec::new();
            if search {
                for dir in crate::execute::search_directories(&path) {
                    if Instant::now() >= deadline {
                        return None;
                    }
                    let candidate = dir.join(&swap);
                    if !ignore.contains(&candidate) {
                        paths.push(candidate);
                    }
                }
            }
            if cached.is_some() || !paths.is_empty() {
                lookups.push((swap, cached, paths));
            }
        }
        let best = if lookups.is_empty() {
            local
        } else {
            probe_files(lookups, verify, local, deadline, &waiting)
        }?;
        if waiting() || Instant::now() >= deadline {
            return None;
        }
        let mut line = self.source.trim_end_matches('\n').to_owned();
        line.replace_range(self.name.clone(), &best);
        Some(line)
    }
}

// A stat on a remote PATH can block beyond the display budget. The worker owns
// only its path snapshot. It cannot change shell state or paint a late result.
fn probe_files(
    lookups: Vec<(String, Option<crate::execute::hash::Entry>, Vec<PathBuf>)>,
    verify: bool,
    mut best: Option<String>,
    deadline: Instant,
    waiting: &impl Fn() -> bool,
) -> Option<String> {
    super::probe::Worker::Correction.run(deadline, waiting, move |stop| {
        for (name, cached, paths) in lookups {
            if stop() {
                return None;
            }
            let available = cached
                .and_then(|entry| entry.probe(verify))
                .unwrap_or_else(|| {
                    paths
                        .iter()
                        .take_while(|_| !stop())
                        .any(|path| crate::execute::executable(path))
                });
            if stop() || available && best.replace(name).is_some() {
                return None;
            }
        }
        best
    })
}
