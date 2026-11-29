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
            let cached = session.hashes.correction_paths(&swap);
            let search = cached.is_none() || session.posix || session.shopt.checkhash;
            let mut paths = cached.unwrap_or_default();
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
            if !paths.is_empty() {
                lookups.push((swap, paths));
            }
        }
        let best = if lookups.is_empty() {
            local
        } else {
            probe_files(lookups, local, deadline, &waiting)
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
    lookups: Vec<(String, Vec<PathBuf>)>,
    mut best: Option<String>,
    deadline: Instant,
    waiting: &impl Fn() -> bool,
) -> Option<String> {
    use std::cell::RefCell;
    use std::sync::mpsc;
    thread_local! {
        static WORKER: RefCell<Option<std::thread::JoinHandle<()>>> = const { RefCell::new(None) };
    }
    let (send, recv) = mpsc::channel();
    WORKER.with_borrow_mut(|slot| {
        if slot.as_ref().is_some_and(|w| !w.is_finished()) {
            return None;
        }
        // The editor thread handles shell signals, including trapped signals.
        let mut all = unsafe { std::mem::zeroed() };
        unsafe { libc::sigfillset(&mut all) };
        let _mask = crate::traps::SignalMask::block(&all).ok()?;
        *slot = Some(
            std::thread::Builder::new()
                .spawn(move || {
                    for (name, paths) in lookups {
                        for path in paths {
                            if Instant::now() >= deadline {
                                return;
                            }
                            if crate::execute::executable(&path) {
                                if best.replace(name).is_some() {
                                    return;
                                }
                                break;
                            }
                        }
                    }
                    let _ = send.send(best);
                })
                .ok()?,
        );
        Some(())
    })?;
    while !waiting() && Instant::now() < deadline {
        match recv.recv_timeout(Duration::from_millis(1)) {
            Ok(result) => return result,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    None
}
