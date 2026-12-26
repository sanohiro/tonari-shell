// Named descriptors have effects while redirections are still being expanded.
// For example, the second redirect in 'exec {out}>file 3>&$out' sees the first.
use super::*;
use std::os::fd::RawFd;

#[derive(Default)]
pub(super) struct Scope {
    restore: Vec<(RawFd, SavedFd)>,
    stdin_replaced: bool,
    exec: bool,
    changed: Vec<(RawFd, bool)>,
    isolated: bool,
    permanent: bool,
    pub(super) enclosing_depth: bool,
    preapplied_trace_fd: Option<Option<RawFd>>,
    exec_trace_release: Option<RawFd>,
}

impl Scope {
    pub(super) fn command(isolated: bool) -> Self {
        Self {
            isolated,
            ..Self::default()
        }
    }

    fn redirect(
        &mut self,
        session: &mut Session,
        raw: Redirect<Word>,
        status: u8,
        captured: &Cell<Option<u8>>,
    ) -> io::Result<bool> {
        let mut exp = Expansion::new(session, status, captured);
        let (first, second) = prepare_redirect(raw, &mut exp).map_err(io::Error::other)?;
        for mut r in std::iter::once(first).chain(second) {
            let variable = r.variable.take();
            let name = variable.as_deref();
            let close = r.target == Target::Duplicate && r.word == "-";
            if let Some(name) = name {
                if close {
                    let element = Expansion::new(session, status, captured)
                        .assignment_element(name)
                        .map_err(io::Error::other)?;
                    let value = match element {
                        Some(element) => element.value(session),
                        None => session.get(name),
                    };
                    r.fd = value
                        .and_then(|s| s.trim().parse::<i32>().ok())
                        .filter(|&fd| fd >= 0)
                        .ok_or_else(|| io::Error::other(format!("{name}: ambiguous redirect")))?;
                } else {
                    if session.readonly(name) {
                        diagnostic!("{name}: readonly variable");
                        return Err(io::Error::other(format!(
                            "{name}: cannot assign fd to variable"
                        )));
                    }
                    // Open first so /dev/fd and duplicate sources see the original table.
                    let source;
                    let action = action(&r);
                    if self.exec
                        && let Some(fd) = action.source_fd()
                        && SavedFd::pending_close(&self.restore, fd)
                    {
                        return Err(io::Error::other(format!("{fd}: Bad file descriptor")));
                    }
                    protect_fds(std::slice::from_ref(&action))?;
                    let fd = match action {
                        Action::Open(_, path, flags) => {
                            let Some(opened) = open_redirect(path, flags, session, status)
                                .map_err(|flow| {
                                    io::Error::other(crate::expansion::Error::control(flow))
                                })?
                            else {
                                return Ok(false);
                            };
                            source = opened;
                            source.as_raw_fd()
                        }
                        Action::HereInput(_, text) => {
                            source = here_input::open(text, libc::PIPE_BUF, session)?;
                            source.as_raw_fd()
                        }
                        Action::Dup(fd, _, _) => {
                            if fd::is_private(fd) {
                                return Err(io::Error::other(format!("{fd}: Bad file descriptor")));
                            }
                            fd
                        }
                        _ => unreachable!(),
                    };
                    let allocated =
                        unsafe { libc::fcntl(fd, libc::F_DUPFD, crate::execute::fd::SHELL_FD_MIN) };
                    if allocated < 0 {
                        let error = io::Error::last_os_error();
                        return Err(io::Error::other(format!(
                            "{fd}: {}",
                            crate::builtins::os_message(&error)
                        )));
                    }
                    if let Err(error) = session.assign_target(name, &allocated.to_string()) {
                        unsafe {
                            libc::close(allocated);
                        }
                        if error == "array subscript out of range" {
                            diagnostic!("{name}: bad array subscript");
                        } else {
                            diagnostic!("{error}");
                        }
                        return Err(io::Error::other(format!(
                            "{name}: cannot assign fd to variable"
                        )));
                    }
                    if !self.permanent && (self.isolated || session.shopt.varredir_close) {
                        self.restore.push((allocated, SavedFd::Closed));
                    }
                    continue;
                }
            }
            let action = action(&r);
            if action.same_fd() {
                session.stdin_redirected |= r.fd == 0;
                continue;
            }
            let actions = std::slice::from_ref(&action);
            protect_fds(actions)?;
            let undo = (!self.permanent).then_some(Undo {
                exec: self.exec,
                standard: &mut [],
                stdin_replaced: &mut self.stdin_replaced,
                extra: &mut self.restore,
            });
            match apply_protected(actions, libc::PIPE_BUF, session, status, undo) {
                Ok(()) => {}
                Err(ApplyFailure::At(_)) => return Ok(false),
                Err(ApplyFailure::Trap(flow)) => {
                    return Err(io::Error::other(crate::expansion::Error::control(flow)));
                }
            }
            self.changed.push((r.fd, action.closes_fd()));
            session.stdin_redirected |= r.fd == 0;
        }
        Ok(true)
    }

    fn install(
        &mut self,
        redirects: Vec<Redirect<Word>>,
        session: &mut Session,
        status: u8,
        child_redirects: bool,
        captured: &Cell<Option<u8>>,
    ) -> Option<(Flow, usize)> {
        for raw in redirects {
            let line = raw.line;
            let flow = match self.redirect(session, raw, status, captured) {
                Ok(true) => continue,
                Ok(false) => Flow::Continue(1),
                Err(error) => {
                    if let Some(expansion) = error
                        .get_ref()
                        .and_then(|e| e.downcast_ref::<crate::expansion::Error>())
                    {
                        expansion.report("");
                        if child_redirects {
                            Flow::Continue(expansion.status)
                        } else {
                            expansion.flow(session)
                        }
                    } else {
                        diagnostic!("{}", crate::builtins::os_message(&error));
                        Flow::Continue(1)
                    }
                }
            };
            return Some((flow, line));
        }
        None
    }

    fn finish(self, session: &mut Session, committed: bool) -> io::Result<()> {
        if committed {
            for (fd, original) in self.restore {
                original.commit(fd);
            }
            for (fd, closed) in self.changed {
                fd_replaced(session, fd, closed);
            }
        } else {
            SavedFd::restore_all(session, self.stdin_replaced, self.restore.into_iter().rev())?;
        }
        Ok(())
    }

    pub(super) fn with_redirects(
        mut self,
        redirects: Vec<Redirect<Word>>,
        session: &mut Session,
        status: u8,
        captured: &Cell<Option<u8>>,
        on_failure: impl FnOnce(&mut Session, Flow, usize) -> Flow,
        run: impl FnOnce(&mut Session) -> io::Result<(Flow, bool)>,
    ) -> io::Result<Flow> {
        let old_input = session.stdin_redirected;
        // A terminating GNU stage can list an EXIT action inherited from word
        // expansion. Only an action installed in this stage runs on its exit.
        let inherited_exit = if self.permanent {
            session.traps.exit_command().cloned()
        } else {
            None
        };
        let applied = at_enclosing_depth(session, self.enclosing_depth, |session| {
            self.install(redirects, session, status, self.isolated, captured)
        });
        if let Some((flow, line)) = applied {
            if self.permanent && matches!(flow, Flow::Continue(_)) {
                // GNU ends this stage on a failed open or dup before executing
                // the command or its EXIT action. Explicit exits retain it.
                session.traps.discard_exit();
            } else {
                session
                    .traps
                    .discard_inherited_exit(inherited_exit.as_ref());
            }
            session.stdin_redirected = old_input;
            if let Some(saved) = self.preapplied_trace_fd {
                session.release_temp_trace_fd(saved);
            }
            let reattach = self.preapplied_trace_fd.take();
            self.finish(session, false)?;
            if let Some(saved) = reattach {
                session.reattach_trace_fd(saved);
            }
            return Ok(on_failure(session, flow, line));
        }
        // Only a descriptor that the undo reopens can carry the caller's sink
        // again. The body may have closed and reused that number.
        let restored_outer_trace = self
            .preapplied_trace_fd
            .take()
            .flatten()
            .filter(|&fd| self.restore.iter().any(|(n, _)| *n == fd));
        let changed = &self.changed;
        let deferred = builtin::release_exec_trace_fd(session, self.exec_trace_release, |fd| {
            changed.iter().any(|(n, _)| *n == fd)
        });
        let result = run(session);
        session
            .traps
            .discard_inherited_exit(inherited_exit.as_ref());
        let committed = matches!(result, Ok((_, true)));
        if !committed {
            session.stdin_redirected = old_input;
        }
        self.finish(session, committed)?;
        if !committed {
            if let Some(fd) = restored_outer_trace {
                session.reattach_restored_trace_fd(fd);
            }
            if let Some(previous) = deferred {
                session.release_replaced_trace_fd(previous);
            }
        }
        result.map(|(flow, _)| flow)
    }
}

fn command(
    mut cmd: PreparedCommand,
    session: &mut Session,
    status: u8,
    final_command: bool,
    forked: bool,
) -> io::Result<Flow> {
    let captured = Cell::new(None);
    let fatal = matches!(builtin::redirect_failure(&cmd, session), Flow::Exit(_));
    let compound = cmd.compound.is_some();
    let isolated_null =
        cmd.words.is_empty() && !compound && isolated_null_redirects(&cmd.deferred_redirects);
    let selected = builtin(&cmd, status, session);
    let persistent = selected.is_some() && builtin::deferred_trace_release(&cmd, session);
    let exec_release = selected.is_some() && builtin::exec_trace_release(&cmd, session);
    let (preapplied, pending) = if selected.is_some() {
        builtin::preapply_trace_fd(&cmd, session, persistent || exec_release)
    } else {
        (None, None)
    };
    let preapplied = Cell::new(preapplied);
    let outer = std::mem::replace(
        &mut session.owed_trace_release,
        pending.filter(|_| persistent),
    );
    let ran = Cell::new(false);
    let result = Scope {
        permanent: stage_owns_redirects(&cmd, session, final_command),
        exec: matches!(selected, Some(Builtin::Exec)),
        enclosing_depth: cmd.enclosing_redirect_depth,
        preapplied_trace_fd: preapplied.get(),
        exec_trace_release: pending.filter(|_| exec_release),
        ..Scope::default()
    }
    .with_redirects(
        std::mem::take(&mut cmd.deferred_redirects),
        session,
        status,
        &captured,
        |session, flow, line| match flow {
            Flow::Continue(code) if fatal => Flow::Exit(code),
            Flow::Continue(code) if compound => {
                builtin::compound_redirect_failure(session, code, line)
            }
            other => other,
        },
        |session| {
            // A forked child closes its coprocess copies only after the
            // redirections, which can name them as in `<&${COPROC[0]}`.
            if forked {
                coprocess::after_fork(session);
            }
            // A null command that needs its own redirect environment returns
            // the setup result. The operand substitutions ran inside it.
            cmd.empty_status = if isolated_null {
                0
            } else {
                captured.get().unwrap_or(cmd.empty_status)
            };
            if let Some(b) = builtin(&cmd, status, session).or_else(|| {
                cmd.prepare_missing_hook(session)
                    .then_some(Builtin::Function)
            }) {
                cmd.preapplied_trace_fd = preapplied.take();
                ran.set(true);
                let flow = eval_builtin(b, &mut cmd, session, status, false);
                let commit = matches!(b, Builtin::Exec) && matches!(flow, Flow::Continue(0));
                Ok((flow, commit))
            } else {
                // The ignored-CHLD path enters this external branch only after fork.
                let external = External::new(&cmd, session)?;
                session.traps.export_child_dispositions();
                Ok((Flow::Continue(external.exec(session, false)), false))
            }
        },
    );
    // A persistent switch releases the caller's sink after the scope.
    let deferred = std::mem::replace(&mut session.owed_trace_release, outer);
    if ran.get()
        && let Some(previous) = deferred
    {
        session.release_replaced_trace_fd(previous);
    }
    result
}

// An outer stage setup failure supplies a process status. The parent applies
// ERR to the completed pipeline. Failures inside the body keep their own scope.
pub(super) fn compound_stage(
    mut raw: SimpleCommand<Word>,
    session: &mut Session,
    status: u8,
) -> io::Result<Flow> {
    let redirects = std::mem::take(&mut raw.redirects);
    let run_body = |session: &mut Session| {
        if let Some(body) = raw.compound.take() {
            Ok(crate::eval::compound(session, body, status, true))
        } else {
            foreground(std::borrow::Cow::Owned(raw), status, true, session)
        }
    };
    if session.parenthesized_subshell || !session.posix {
        return match install_subshell(redirects, session, status) {
            Some(flow) => Ok(flow),
            None => run_body(session),
        };
    }
    Scope::default().with_redirects(
        redirects,
        session,
        status,
        &Cell::new(None),
        |_, flow, _| flow,
        |session| run_body(session).map(|flow| (flow, false)),
    )
}

// These redirects belong to the subshell itself and remain active through EXIT.
pub(super) fn install_subshell(
    redirects: Vec<Redirect<Word>>,
    session: &mut Session,
    status: u8,
) -> Option<Flow> {
    let mut scope = Scope {
        permanent: true,
        ..Scope::default()
    };
    scope
        .install(redirects, session, status, true, &Cell::new(None))
        .map(|(flow, _)| flow)
}

pub(super) fn run(
    mut cmd: PreparedCommand,
    session: &mut Session,
    status: u8,
    replace: bool,
    mut launch: crate::jobs::Launch,
) -> io::Result<Flow> {
    if matches!(
        cmd.compound.as_deref(),
        Some(crate::parser::Command::Subshell(_))
    ) {
        let body = cmd.compound.take().unwrap();
        return Ok(crate::subshell::launch_list(
            session,
            false,
            true,
            |session| {
                if let Some(flow) = install_subshell(cmd.deferred_redirects, session, status) {
                    return flow;
                }
                crate::eval::compound(session, body, status, true)
            },
        ));
    }
    let isolated_null = cmd.words.is_empty()
        && cmd.compound.is_none()
        && isolated_null_redirects(&cmd.deferred_redirects);
    let local = !isolated_null && builtin(&cmd, status, session).is_some();
    if !local && !isolated_null && !replace {
        // Diagnostics and command_not_found_handle still run with the child's
        // redirects. Only the command hash is an effect in the parent.
        if let Ok(path) = hash::resolve_command(session, &cmd) {
            cmd.resolved = path;
        }
    }
    if local || replace && launch.group.is_none() && !session.traps.child_ignores_chld() {
        return command(cmd, session, status, replace, false);
    }
    let _interrupt = crate::traps::ForegroundInterrupt::new(session, true);
    let pid = session.fork_shell_then(|session| launch.pipeline_child(&mut session.traps))?;
    if pid == 0 {
        session.jobs.forked(false);
        let code = match command(cmd, session, status, replace, true) {
            Ok(flow) => flow.child_status(),
            Err(e) => {
                diagnostic!("{e}");
                1
            }
        };
        crate::subshell::exit_child(session, code)
    }
    launch.parent(pid);
    if launch.group.is_none() {
        return wait_foreground(pid, session).map(Flow::Continue);
    }
    let (code, _) = session.jobs.finish(
        launch,
        vec![Ok(pid)],
        cmd.words.join(" "),
        Box::default(),
        false,
        &mut session.pipe_status,
    )?;
    Ok(Flow::Continue(code))
}
