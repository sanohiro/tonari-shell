use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
use std::rc::Rc;

use crate::{Session, parser::Statement};

struct Endpoint {
    fd: Cell<Option<RawFd>>,
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        if let Some(fd) = self.fd.take() {
            unsafe { libc::close(fd) };
        }
    }
}

#[derive(Default, Clone)]
pub(crate) struct Substitutions {
    active: Vec<Rc<Endpoint>>,
    // A completed process may still be named by wait after its fd closes.
    pub(crate) current_scope: usize,
    pending: Vec<libc::pid_t>,
    last_poll: Option<usize>,
    finished: FinishedStatuses,
}

#[derive(Default, Clone)]
struct FinishedStatuses {
    codes: BTreeMap<libc::pid_t, Finished>,
    order: VecDeque<libc::pid_t>,
}

#[derive(Clone, Copy)]
struct Finished {
    code: u8,
    delivered: bool,
}

impl FinishedStatuses {
    fn insert(&mut self, pid: libc::pid_t, code: u8, delivered: bool) {
        if self.codes.remove(&pid).is_some() {
            self.order.retain(|&p| p != pid);
        }
        while self.codes.len() >= crate::jobs::MAX_FINISHED_STATUSES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.codes.remove(&oldest);
        }
        self.order.push_back(pid);
        self.codes.insert(pid, Finished { code, delivered });
    }

    fn next_event(&mut self, pid: libc::pid_t) -> Option<u8> {
        let finished = self.codes.get_mut(&pid)?;
        if std::mem::replace(&mut finished.delivered, true) {
            return None;
        }
        Some(finished.code)
    }

    fn take(&mut self, pid: libc::pid_t) -> Option<u8> {
        let code = self.codes.remove(&pid)?.code;
        if self.order.front() == Some(&pid) {
            self.order.pop_front();
        } else {
            self.order.retain(|&p| p != pid);
        }
        Some(code)
    }
}

fn status(pid: libc::pid_t, options: i32) -> Option<u8> {
    observed_status(crate::traps::ChildWatch::Direct, pid, options)
}

fn observed_status(watch: crate::traps::ChildWatch, pid: libc::pid_t, options: i32) -> Option<u8> {
    watch.event(pid, options).map_or(Some(127), |event| {
        event.and_then(crate::traps::ChildEvent::exit_status)
    })
}

impl Substitutions {
    pub(crate) fn after_fork(&mut self) {
        // Inherited endpoints can still be used. Only this shell's children can be waited on.
        self.pending.clear();
        self.finished = FinishedStatuses::default();
    }
    pub(crate) fn scope(&self) -> usize {
        self.active.len()
    }
    pub(crate) fn finish(&mut self, start: usize, traps: &mut crate::traps::Traps) {
        self.active.truncate(start);
        crate::session::trim_vec(&mut self.active);
        self.reap(traps);
    }
    pub(crate) fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }
    pub(crate) fn reap(&mut self, traps: &mut crate::traps::Traps) {
        if self.pending.is_empty() {
            return;
        }
        let generation = traps.child_generation();
        if generation.is_some() && generation == self.last_poll {
            return;
        }
        self.last_poll = generation;
        self.reap_pending();
    }
    pub(crate) fn reap_pending(&mut self) {
        self.reap_with_watch(crate::traps::ChildWatch::Background);
    }

    pub(crate) fn reap_with_watch(&mut self, watch: crate::traps::ChildWatch) {
        self.pending.retain(|&pid| {
            if let Some(code) = observed_status(watch, pid, libc::WNOHANG) {
                self.finished.insert(pid, code, false);
                false
            } else {
                true
            }
        });
        crate::session::trim_vec(&mut self.pending);
    }

    pub(crate) fn pending_pids(&self) -> &[libc::pid_t] {
        &self.pending
    }

    pub(crate) fn unreport(&mut self, pid: libc::pid_t) {
        if let Some(entry) = self.finished.codes.get_mut(&pid) {
            entry.delivered = false;
        }
    }

    pub(crate) fn take_unreported(&mut self) -> Option<(u8, libc::pid_t)> {
        let pid = *self.finished.order.iter().find(|pid| {
            self.finished
                .codes
                .get(pid)
                .is_some_and(|entry| !entry.delivered)
        })?;
        self.finished.take(pid).map(|code| (code, pid))
    }

    pub(crate) fn forget(&mut self, pid: libc::pid_t) {
        self.finished.take(pid);
    }

    pub(crate) fn knows(&self, pid: libc::pid_t) -> bool {
        self.pending.contains(&pid) || self.finished.codes.contains_key(&pid)
    }

    pub(crate) fn poll_next(
        &mut self,
        selected: &[libc::pid_t],
        all: bool,
    ) -> (Option<(u8, libc::pid_t)>, bool) {
        if let Some((pid, code)) = selected.iter().find_map(|&pid| {
            // An explicit PID can retrieve a saved status again. The
            // unfiltered wait consumes each completion event only once.
            let code = if all {
                self.finished.next_event(pid)
            } else {
                self.finished.codes.get_mut(&pid).map(|entry| {
                    entry.delivered = true;
                    entry.code
                })
            };
            code.map(|code| (pid, code))
        }) {
            return (Some((code, pid)), false);
        }
        let mut running = false;
        let mut ready = None;
        self.pending.retain(|&pid| {
            let eligible = all || selected.contains(&pid);
            if eligible && ready.is_some() {
                return true;
            }
            if let Some(code) = status(pid, libc::WNOHANG) {
                let deliver = eligible;
                if deliver {
                    ready = Some((code, pid));
                }
                self.finished.insert(pid, code, deliver);
                false
            } else {
                running |= eligible;
                true
            }
        });
        (ready, running)
    }

    pub(crate) fn wait(
        &mut self,
        pid: libc::pid_t,
        mask: Option<&crate::traps::WaitMask>,
        jobs: &mut crate::jobs::Jobs,
        keep_status: bool,
    ) -> Option<u8> {
        if keep_status && let Some(entry) = self.finished.codes.get(&pid) {
            return Some(entry.code);
        }
        if let Some(code) = self.finished.take(pid) {
            return Some(code);
        }
        let i = self.pending.iter().position(|&child| child == pid)?;
        self.pending.swap_remove(i);
        if let Some(mask) = mask {
            loop {
                if let Some(code) = mask.interrupt_status() {
                    self.pending.push(pid);
                    return Some(code);
                }
                // The selected PID is outside the pending list until its wait returns.
                jobs.poll();
                self.reap_pending();
                if let Some(code) = status(pid, libc::WNOHANG) {
                    if let Some(signal) = mask.interrupt_status() {
                        self.finished.insert(pid, code, false);
                        return Some(signal);
                    }
                    if keep_status {
                        self.finished.insert(pid, code, false);
                    }
                    return Some(code);
                }
                if let Some(signal) = mask.interrupt_status() {
                    self.pending.push(pid);
                    return Some(signal);
                }
                mask.suspend();
            }
        }
        let code = status(pid, 0)?;
        if keep_status {
            self.finished.insert(pid, code, false);
        }
        Some(code)
    }

    pub(super) fn replaced(&mut self, fd: RawFd) {
        for end in &self.active {
            if end.fd.get() == Some(fd) {
                end.fd.set(None);
            }
        }
    }
}

pub(crate) fn launch(
    session: &mut Session,
    body: Vec<Statement>,
    input: bool,
    prior: u8,
    assignments: &[(String, String)],
) -> Result<String, &'static str> {
    let (read, write) = super::pipe().map_err(|_| "cannot create process substitution pipe")?;
    let (keep, child, target) = if input {
        (read, write, 1)
    } else {
        (write, read, 0)
    };
    // Favor numbers above the descriptors normally named by scripts. On a low
    // descriptor limit the pipe's own (nonstandard) number works equally well.
    let high = unsafe {
        libc::fcntl(
            keep.as_raw_fd(),
            libc::F_DUPFD_CLOEXEC,
            crate::execute::fd::PROCESS_SUBSTITUTION_MIN,
        )
    };
    let keep = if high >= 0 {
        drop(keep);
        unsafe { OwnedFd::from_raw_fd(high) }
    } else {
        keep
    };
    session.jobs.poll_changes(&mut session.traps);
    let pid = session
        .fork_shell_then(|session| {
            super::reset_child_signals();
            if !session.interactive && !session.jobs.controlling() {
                session.traps.ignore_async(libc::SIGINT);
                session.traps.ignore_async(libc::SIGQUIT);
            }
        })
        .map_err(|_| "cannot fork process substitution")?;
    if pid == 0 {
        drop(keep);
        // Only this substitution owns its endpoint. A sibling retaining a
        // writer can delay EOF even after the parent closes its command scope.
        for endpoint in session
            .substitutions
            .active
            .drain(session.substitutions.current_scope..)
        {
            if let Some(fd) = endpoint.fd.take() {
                unsafe {
                    libc::close(fd);
                }
            }
        }
        if super::duplicate(child.as_raw_fd(), target).is_err() {
            unsafe { libc::_exit(1) }
        }
        drop(child);
        session.enter_subshell();
        session.substitution_shell = true;
        session.discard_status.get_or_insert(1);
        session.jobs.quiet = true;
        session.trace_depth += 1;
        session.verbose = false;
        session.jobs.forked(true);
        session.interactive = false;
        session.command_string = false;
        session.bind(assignments);
        let status = crate::execute_program(session, body, prior, true).child_status();
        crate::subshell::exit_child(session, status)
    }
    drop(child);
    let fd = keep.as_raw_fd();
    if unsafe { libc::fcntl(fd, libc::F_SETFD, 0) } < 0 {
        drop(keep);
        unsafe { libc::kill(pid, libc::SIGKILL) };
        status(pid, 0);
        return Err("cannot inherit process substitution descriptor");
    }
    // PID reuse supersedes the completed substitution before callers can wait.
    session.substitutions.finished.take(pid);
    session.substitutions.active.push(Rc::new(Endpoint {
        fd: Cell::new(Some(keep.into_raw_fd())),
    }));
    crate::traps::note_action_children(std::iter::once(pid));
    session.substitutions.pending.push(pid);
    session.substitutions.last_poll = None;
    session.last_background = Some(pid);
    Ok(format!("/dev/fd/{fd}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_history_evicts_by_age_across_pid_wrap() {
        let mut history = FinishedStatuses::default();
        for i in 0..crate::jobs::MAX_FINISHED_STATUSES as i32 {
            history.insert(10000 + i, 2, false);
        }
        history.insert(5, 7, false);
        history.insert(6, 8, true);
        assert_eq!(history.take(10000), None);
        assert_eq!(history.take(10001), None);
        assert_eq!(history.next_event(6), None);
        assert_eq!(history.take(6), Some(8));
        assert_eq!(history.next_event(5), Some(7));
        assert_eq!(history.next_event(5), None);
        assert_eq!(history.take(5), Some(7));
        assert_eq!(history.take(5), None);
    }

    #[test]
    fn duplicate_pid_reinsertion_keeps_bound() {
        let mut history = FinishedStatuses::default();
        for i in 0..crate::jobs::MAX_FINISHED_STATUSES as i32 {
            history.insert(1000 + i, 1, false);
        }
        history.insert(1001, 9, false);
        assert_eq!(history.codes.len(), crate::jobs::MAX_FINISHED_STATUSES);
        assert!(history.codes.contains_key(&1000));
        for i in 0..10 {
            history.insert(5000 + i, 3, false);
        }
        assert!(history.codes.len() <= crate::jobs::MAX_FINISHED_STATUSES);
        assert_eq!(history.order.len(), history.codes.len());
    }
}
