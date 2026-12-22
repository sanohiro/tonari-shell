use super::*;

fn list_kill_signals(args: &[String], posix: bool) -> u8 {
    let mut out = crate::builtins::stdout_for("kill");
    let mut status = 0;
    if args.is_empty() {
        if posix {
            static NAMES: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
                let mut text = String::new();
                for (name, _) in crate::traps::signals().filter(|s| s.1 > 0) {
                    if !text.is_empty() {
                        text.push(' ');
                    }
                    text.push_str(name);
                }
                text.push('\n');
                text
            });
            return u8::from(out.write_all(NAMES.as_bytes()).is_err());
        }
        return u8::from(crate::traps::print_signal_table(&mut out).is_err());
    }
    for arg in args {
        let result = if let Some(n) = crate::builtins::integer_operand(arg) {
            // A shell wait status encodes the signal once as 128 + signal.
            let number = if n > 128 { n - 128 } else { n };
            crate::traps::signals()
                .find(|s| i64::from(s.1) == number)
                .map(|(name, _)| writeln!(out, "{name}"))
        } else {
            crate::traps::listed_number(arg, posix).map(|n| writeln!(out, "{n}"))
        };
        let Some(result) = result else {
            // stderr is unbuffered. Submit the whole diagnostic in one write.
            if !crate::stderr_silenced() {
                let message = format!("tonari: kill: {arg}: invalid signal specification\n");
                let _ = io::stderr().write_all(message.as_bytes());
            }
            status = 1;
            continue;
        };
        if result.is_err() {
            return 1;
        }
    }
    status
}

fn kill(jobs: &Jobs, mut args: &[String], posix: bool) -> u8 {
    let mut choice = None;
    let mut listing = false;
    while let Some((flag, rest)) = args.split_first() {
        match flag.as_str() {
            "-l" | "-L" => listing = true,
            "--" => {
                args = rest;
                break;
            }
            "-?" => {
                diagnostic!("kill: expected signal and PID or job");
                return 2;
            }
            "-s" | "-n" => {
                let Some((signal, rest)) = rest.split_first() else {
                    diagnostic!("kill: {flag}: option requires an argument");
                    return 1;
                };
                choice = Some(signal.as_str());
                args = rest;
                continue;
            }
            s if matches!(s.as_bytes(), [b'-', b'n', ch, ..] if ch.is_ascii_digit())
                || matches!(s.as_bytes(), [b'-', b's', ch, ..] if ch.is_ascii_alphabetic()) =>
            {
                choice = Some(&s[2..]);
            }
            s if choice.is_none() && s.starts_with('-') => choice = Some(&s[1..]),
            _ => break,
        }
        args = rest;
    }
    if listing {
        return list_kill_signals(args, posix);
    }
    let sig = if let Some(name) = choice {
        let Some(sig) = crate::traps::number(name)
            .filter(|_| !posix || !name.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("SIG")))
        else {
            diagnostic!("kill: {name}: invalid signal specification");
            return 1;
        };
        sig
    } else {
        libc::SIGTERM
    };
    if args.is_empty() {
        diagnostic!("kill: expected PID or job");
        return 2;
    }
    let mut succeeded = false;
    let mut failed = false;
    for spec in args {
        let send = |pid| unsafe { libc::kill(pid, sig) == 0 };
        if spec.starts_with('%') {
            let markers = marked_jobs(&[&jobs.inherited, &jobs.table]);
            let Some(job) = list_position(jobs, spec, markers).and_then(|i| jobs.all_jobs().nth(i))
            else {
                report_missing("kill", spec, &[&jobs.inherited, &jobs.table]);
                failed = true;
                continue;
            };
            let terminate = matches!(sig, libc::SIGTERM | libc::SIGHUP);
            if job.complete() {
                if let Some(group) = job.group {
                    diagnostic!(
                        "kill: ({group}) - {}",
                        crate::builtins::os_message(&io::Error::from_raw_os_error(libc::ESRCH))
                    );
                } else {
                    diagnostic!("kill: {spec}: job has completed");
                }
                failed = true;
                continue;
            }
            let mut sent = false;
            if let Some(group) = job.group {
                sent = send(-group);
                if sent && terminate && job.stopped() {
                    unsafe { libc::kill(-group, libc::SIGCONT) };
                }
            } else {
                for process in &job.children {
                    if process.pid > 0
                        && !matches!(process.state, State::Done(_))
                        && send(process.pid)
                    {
                        sent = true;
                        if terminate && matches!(process.state, State::Stopped(_)) {
                            unsafe { libc::kill(process.pid, libc::SIGCONT) };
                        }
                    }
                }
            }
            if sent {
                succeeded = true;
            } else {
                diagnostic!("kill: {spec}: could not signal target");
                failed = true;
            }
        } else if let Some(pid) = crate::builtins::integer_in_range::<pid_t>(spec) {
            if send(pid) {
                succeeded = true;
            } else {
                diagnostic!(
                    "kill: ({pid}) - {}",
                    crate::builtins::os_message(&io::Error::last_os_error())
                );
                failed = true;
            }
        } else {
            diagnostic!("kill: `{spec}': not a pid or valid job spec");
            failed = true;
        }
    }
    u8::from(!succeeded || (posix && failed))
}

#[derive(Default)]
struct WaitOptions<'a> {
    next: bool,
    force: bool,
    variable: Option<&'a str>,
}

impl<'a> WaitOptions<'a> {
    fn parse(mut args: &'a [String]) -> Option<(Self, &'a [String])> {
        let mut options = Self::default();
        while let Some(arg) = crate::builtins::flags::next(&mut args) {
            let mut flags = arg[1..].chars();
            while let Some(flag) = flags.next() {
                match flag {
                    'n' => options.next = true,
                    'f' => options.force = true,
                    'p' => {
                        let Some(variable) =
                            crate::builtins::flags::value(flags.as_str(), &mut args)
                        else {
                            diagnostic!("wait: -p: option requires an argument");
                            return None;
                        };
                        options.variable = Some(variable);
                        break;
                    }
                    _ => {
                        diagnostic!("wait: -{flag}: invalid option");
                        return None;
                    }
                }
            }
        }
        Some((options, args))
    }
}

fn wait_builtin(args: &[String], session: &mut Session, last: u8) -> crate::Flow {
    let Some((options, ids)) = WaitOptions::parse(args) else {
        diagnostic!("wait: usage: wait [-fn] [-p var] [id ...]");
        return crate::Flow::Continue(2);
    };
    if let Some(name) = options.variable
        && let Err(error) = session.prepare_wait_target(name)
    {
        diagnostic!("wait: {name}: {error}");
        return crate::Flow::Continue(1);
    }
    if options.next && session.traps.in_child_trap() {
        return crate::Flow::Continue(127);
    }
    let waited = if options.next {
        let (selected, substitutions, finished) = next_candidates(session, ids);
        resume_wait(session, last, |session| {
            wait_next(
                session,
                &selected,
                &substitutions,
                &finished,
                ids.is_empty(),
                options.force,
            )
        })
    } else if ids.is_empty() || !session.traps.catches(libc::SIGCHLD) {
        resume_wait(session, last, |session| {
            wait_for_ids(session, ids, options.force)
        })
    } else {
        let mut result = Ok((0, None));
        for spec in ids {
            // A CHLD action can add a new current job. Pin this operand
            // and keep the cursor on it until it finishes.
            let pinned = spec
                .starts_with('%')
                .then(|| session.jobs.select(spec, None))
                .flatten()
                .map(|i| format!("%{}", session.jobs.table[i].id));
            let operand = std::slice::from_ref(pinned.as_ref().unwrap_or(spec));
            result = resume_wait(session, last, |session| {
                wait_for_ids(session, operand, options.force)
            });
            if !matches!(result, Ok((0..=128, _)) | Ok((_, Some(_)))) {
                break;
            }
        }
        result
    };
    let (code, pid) = match waited {
        Ok(pair) => pair,
        Err(flow) => return flow,
    };
    if let (Some(name), Some(pid)) = (options.variable, pid)
        && let Err(error) = session.assign_wait_pid(name, pid)
    {
        diagnostic!("wait: {name}: {error}");
        return crate::Flow::Continue(1);
    }
    crate::Flow::Continue(code)
}

fn resume_wait(
    session: &mut Session,
    last: u8,
    mut wait: impl FnMut(&mut Session) -> (u8, Option<pid_t>),
) -> Result<(u8, Option<pid_t>), crate::Flow> {
    loop {
        let result = wait(session);
        if result != (signal_status(libc::SIGCHLD), None) || session.posix {
            return Ok(result);
        }
        let flow = crate::traps::dispatch(session, last);
        if !matches!(flow, crate::Flow::Continue(_)) {
            return Err(flow);
        }
    }
}

fn next_candidates(session: &Session, ids: &[String]) -> (Vec<u32>, Vec<pid_t>, Vec<pid_t>) {
    let jobs = &session.jobs;
    let mut selected = Vec::with_capacity(ids.len());
    let mut substitutions = Vec::new();
    let mut finished = Vec::new();
    for spec in ids {
        let pid = crate::builtins::integer_in_range::<pid_t>(spec);
        if let Some(index) = jobs.select(spec, pid) {
            selected.push(jobs.table[index].id);
        } else if let Some(pid) = pid
            && session.substitutions.knows(pid)
        {
            substitutions.push(pid);
        } else if let Some(pid) = pid
            && let Some(entry) = jobs.finished.iter().rev().find(|(p, _, _)| *p == pid)
        {
            if !entry.2 {
                finished.push(pid);
            }
        } else {
            if pid.is_some() {
                diagnostic!("wait: `{spec}': not a pid or valid job spec");
            } else if spec.starts_with('%') {
                report_missing("wait", spec, &[&jobs.table]);
            } else {
                diagnostic!("wait: warning: {spec}: job specification requires leading `%'");
                diagnostic!("wait: `{spec}': not a pid or valid job spec");
            }
        }
    }
    selected.sort_unstable();
    if ids.is_empty() && session.traps.catches(libc::SIGCHLD) {
        substitutions.extend_from_slice(session.substitutions.pending_pids());
    }
    (selected, substitutions, finished)
}

fn wait_next(
    session: &mut Session,
    selected: &[u32],
    substitutions: &[pid_t],
    finished: &[pid_t],
    all: bool,
    force: bool,
) -> (u8, Option<pid_t>) {
    let jobs = &mut session.jobs;
    // Blocking SIGCHLD before polling closes the check/sleep race. Reap
    // only registered job PIDs so enclosing pipelines retain their status.
    let Ok(mask) = crate::traps::WaitMask::builtin_wait(&session.traps) else {
        return (1, None);
    };
    loop {
        if let Some(code) = mask.interrupt_status() {
            return (code, None);
        }
        jobs.poll();
        if let Some(code) = mask.interrupt_status() {
            return (code, None);
        }
        if !all {
            for &pid in finished {
                if let Some(i) = jobs
                    .finished
                    .iter()
                    .rposition(|(p, _, consumed)| *p == pid && !consumed)
                {
                    let code = jobs.finished[i].1;
                    if session.posix {
                        jobs.finished.remove(i);
                    } else {
                        jobs.finished[i].2 = true;
                    }
                    return (code, Some(pid));
                }
            }
        }
        let mut running = false;
        for (i, job) in jobs.table.iter().enumerate() {
            if !all && selected.binary_search(&job.id).is_err() {
                continue;
            }
            if job.complete() {
                let marker = if session.interactive {
                    job_marker(job.id, marked_jobs(&[&jobs.table]))
                } else {
                    ' '
                };
                let job = jobs.table.remove(i);
                report_waited(&job, None, session.interactive, session.posix, marker);
                let pid = job.last_pid();
                jobs.remember(&job, true);
                return (job.status(), pid);
            }
            running |= force || job.active();
        }
        if all
            && session.posix
            && let Some((code, pid)) = session.substitutions.take_unreported()
        {
            return (code, Some(pid));
        }
        let (ready, substitutions_running) = session.substitutions.poll_next(substitutions, all);
        if let Some(code) = mask.interrupt_status() {
            if let Some((_, pid)) = ready {
                session.substitutions.unreport(pid);
            }
            return (code, None);
        }
        if let Some((code, pid)) = ready {
            if session.posix {
                session.substitutions.forget(pid);
            }
            return (code, Some(pid));
        }
        if !running && !substitutions_running {
            return (127, None);
        }
        mask.suspend();
    }
}

fn report_waited(job: &Job, pid: Option<pid_t>, interactive: bool, posix: bool, marker: char) {
    if job.foreground_notice || job.listed || !job.complete() {
        return;
    }
    if interactive {
        let _ = job_line(
            &mut io::stderr().lock(),
            job,
            marker,
            &job.display_state(posix),
        );
    } else if !posix
        && let Some(child) = job
            .children
            .iter()
            .rev()
            .find(|p| pid.is_none_or(|id| p.pid == id))
        && let Some(sig) = child.signal
        && !matches!(sig, libc::SIGINT | libc::SIGTERM | libc::SIGPIPE)
        && let Some(reason) = signal_description(sig)
    {
        stderr_line!("{} {reason:<26} {}", child.pid, job.name);
    }
}

// While waiting on one job, keep the other owned children waitable by PID
// without leaving their completed processes in the kernel.
fn wait_job(
    jobs: &mut Jobs,
    index: usize,
    substitutions: &mut crate::execute::process_substitution::Substitutions,
    mask: Option<&crate::traps::WaitMask>,
    force: bool,
    siblings: bool,
    watch: crate::traps::ChildWatch,
) -> std::io::Result<Option<u8>> {
    if let Some(mask) = mask.filter(|_| siblings) {
        loop {
            if let Some(code) = mask.interrupt_status() {
                return Ok(Some(code));
            }
            // Check the awaited job before scanning every sibling: each live
            // child costs a waitpid(2). Siblings are reaped on a later poll.
            jobs.poll_one(index, watch);
            let job = &jobs.table[index];
            if job.complete() || !force && !job.active() {
                return Ok(None);
            }
            jobs.poll_with_watch(watch);
            substitutions.reap_with_watch(watch);
            if let Some(code) = mask.interrupt_status() {
                return Ok(Some(code));
            }
            let job = &jobs.table[index];
            if job.complete() || !force && !job.active() {
                return Ok(None);
            }
            mask.suspend();
        }
    }
    jobs.table[index].wait(mask, force, false)
}

fn wait_for_ids(session: &mut Session, ids: &[String], force: bool) -> (u8, Option<pid_t>) {
    let force = force || !session.jobs.controlling();
    let siblings = session.traps.catches(libc::SIGCHLD)
        || session.jobs.table.len() > 1
        || !session.jobs.detached.is_empty()
        || session.substitutions.has_pending();
    let mask = if siblings {
        crate::traps::WaitMask::builtin_wait(&session.traps).map(Some)
    } else {
        crate::traps::WaitMask::new(&session.traps)
    };
    let Ok(mask) = mask else {
        return (1, None);
    };
    let jobs = &mut session.jobs;
    if ids.is_empty() {
        let watch = crate::traps::ChildWatch::BareWait(session.last_background);
        jobs.poll_with_watch(watch);
        // A noninteractive Bash reader keeps the last asynchronous PID if it
        // had already completed before wait began. Earlier statuses expire.
        let completed = session.last_background.and_then(|pid| {
            jobs.table
                .iter()
                .find(|job| {
                    !session.interactive
                        && !job.listed
                        && job.complete()
                        && job.last_pid() == Some(pid)
                })
                .map(|job| (pid, job.status()))
        });
        let markers = if session.interactive {
            marked_jobs(&[&jobs.table])
        } else {
            (None, None)
        };
        for i in 0..jobs.table.len() {
            let done_at_entry = jobs.table[i].complete();
            let waited = wait_job(
                jobs,
                i,
                &mut session.substitutions,
                mask.as_ref(),
                force,
                siblings,
                watch,
            );
            let job = &jobs.table[i];
            match waited {
                Ok(Some(code)) => return (code, None),
                Ok(None) if job.stopped() => {
                    diagnostic!(
                        "wait: warning: job {}[{}] stopped",
                        job.id,
                        job.last_pid().unwrap_or(0)
                    );
                }
                Ok(None) if done_at_entry && session.command_string && !session.interactive => {}
                Ok(None) => report_waited(
                    job,
                    None,
                    session.interactive,
                    session.posix,
                    job_marker(job.id, markers),
                ),
                Err(_) => return (127, None),
            }
        }
        if !session.traps.in_child_trap() {
            jobs.table.retain(Job::stopped);
            jobs.finished.clear();
            jobs.finished
                .extend(completed.map(|(pid, code)| (pid, code, false)));
        }
        if let Some(pid) = session.last_background {
            let _ =
                session
                    .substitutions
                    .wait(pid, mask.as_ref(), jobs, session.traps.in_child_trap());
            if let Some(code) = mask
                .as_ref()
                .and_then(crate::traps::WaitMask::interrupt_status)
            {
                return (code, None);
            }
        }
        return (0, None);
    }
    let mut result = (0, None);
    'operands: for spec in ids {
        let number = spec
            .as_bytes()
            .first()
            .filter(|c| c.is_ascii_digit())
            .and_then(|_| crate::builtins::integer_in_range::<pid_t>(spec))
            .filter(|&pid| pid > 0);
        if let Some(i) = jobs.select(spec, number) {
            if let Some(pid) = number.filter(|pid| jobs.table[i].last_pid() != Some(*pid)) {
                let member_mask;
                let mask = if let Some(mask) = &mask {
                    mask
                } else {
                    let Ok(new_mask) = crate::traps::WaitMask::builtin_wait(&session.traps) else {
                        return (1, None);
                    };
                    member_mask = new_mask;
                    &member_mask
                };
                let index = jobs.table[i]
                    .children
                    .iter()
                    .position(|p| p.pid == pid)
                    .unwrap();
                loop {
                    let watch = crate::traps::ChildWatch::ExceptPid(pid);
                    jobs.poll_with_watch(watch);
                    session.substitutions.reap_with_watch(watch);
                    if let Some(code) = mask.interrupt_status() {
                        return (code, None);
                    }
                    let child = &mut jobs.table[i].children[index];
                    result = match child.state {
                        _ if child.wait_consumed => {
                            diagnostic!("wait: pid {pid} is not a child of this shell");
                            (127, None)
                        }
                        State::Done(code) => {
                            child.wait_consumed = session.posix;
                            (code, Some(pid))
                        }
                        State::Stopped(code) if !force => (code, Some(pid)),
                        _ => {
                            mask.suspend();
                            continue;
                        }
                    };
                    continue 'operands;
                }
            }
            let job = &mut jobs.table[i];
            if job.stopped() && !force {
                diagnostic!("warning: wait_for_job: job {} is stopped", job.id);
            }
            let watch = crate::traps::ChildWatch::ExceptJob(job.id);
            let waited = wait_job(
                jobs,
                i,
                &mut session.substitutions,
                mask.as_ref(),
                force,
                siblings,
                watch,
            );
            let job = &jobs.table[i];
            result = match waited {
                Ok(Some(code)) => return (code, None),
                Ok(None) => (job.status(), number.or_else(|| job.last_pid())),
                Err(_) => {
                    result = (127, None);
                    continue;
                }
            };
            if !job.stopped() && !session.traps.in_child_trap() {
                let marker = if session.interactive {
                    job_marker(job.id, marked_jobs(&[&jobs.table]))
                } else {
                    ' '
                };
                let job = jobs.table.remove(i);
                report_waited(&job, number, session.interactive, session.posix, marker);
                if !session.posix {
                    jobs.remember(&job, false);
                }
            }
        } else if let Some(pid) = number {
            if let Some(i) = jobs.finished.iter().rposition(|(p, _, _)| *p == pid) {
                result = (jobs.finished[i].1, Some(pid));
                if session.posix {
                    jobs.finished.remove(i);
                }
            } else if let Some(code) =
                session
                    .substitutions
                    .wait(pid, mask.as_ref(), jobs, !session.posix)
            {
                if let Some(interrupted) = mask
                    .as_ref()
                    .and_then(crate::traps::WaitMask::interrupt_status)
                {
                    return (interrupted, None);
                }
                result = (code, Some(pid));
            } else {
                diagnostic!("wait: pid {spec} is not a child of this shell");
                result = (127, None);
            }
        } else {
            if spec.starts_with('%') {
                report_missing("wait", spec, &[&jobs.table]);
            } else if !spec.is_empty() && spec.bytes().all(|b| b.is_ascii_digit()) {
                diagnostic!("wait: pid {spec} is not a child of this shell");
            } else {
                diagnostic!("wait: `{spec}': not a pid or valid job spec");
            }
            result = (
                if spec.starts_with('%')
                    || !spec.is_empty() && spec.bytes().all(|b| b.is_ascii_digit())
                {
                    127
                } else {
                    1
                },
                None,
            );
        }
    }
    result
}

pub(super) fn marked_jobs(tables: &[&[Job]]) -> (Option<u32>, Option<u32>) {
    let jobs = tables.iter().flat_map(|table| table.iter());
    // When a stopped job terminates, reset the markers to jobs that survived
    // its reap cycle. A surviving job keeps its marker until the next reset.
    let reset = jobs
        .clone()
        .filter(|job| job.was_stopped)
        .filter_map(|job| job.completed_at)
        .max();
    let mut current = None;
    let mut previous = None;
    for job in jobs.filter(|job| {
        !job.foreground_notice
            && job
                .completed_at
                .is_none_or(|completed| Some(completed) > reset)
    }) {
        let rank = Some((job.stopped_at, job.id));
        if rank > current {
            previous = current;
            current = rank;
        } else if rank > previous {
            previous = rank;
        }
    }
    (
        current.map(|(_, id)| id),
        previous.or(current).map(|(_, id)| id),
    )
}

pub(super) fn job_marker(id: u32, (current, previous): (Option<u32>, Option<u32>)) -> char {
    if Some(id) == current {
        '+'
    } else if Some(id) == previous {
        '-'
    } else {
        ' '
    }
}

pub(super) fn job_line(
    out: &mut dyn Write,
    job: &Job,
    marker: char,
    state: &str,
) -> io::Result<()> {
    let bg = if job.active() { " &" } else { "" };
    writeln!(out, "[{}]{marker}  {state:<26} {}{bg}", job.id, job.name)
}

pub(super) fn job_matches(name: &str, spec: &str) -> bool {
    match spec.strip_prefix('?') {
        Some(part) => name.contains(part),
        None => name.starts_with(spec),
    }
}

#[cold]
pub(super) fn report_missing(command: &str, spec: &str, tables: &[&[Job]]) {
    let jobs = tables.iter().flat_map(|table| table.iter());
    let name = spec.strip_prefix('%').unwrap_or(spec);
    if !name.is_empty() && jobs.filter(|j| job_matches(&j.name, name)).nth(1).is_some() {
        let pattern = name.strip_prefix('?').unwrap_or(name);
        diagnostic!("{command}: {pattern}: ambiguous job spec");
    }
    diagnostic!("{command}: {spec}: no such job");
}

pub(super) fn list_position(
    jobs: &Jobs,
    spec: &str,
    markers: (Option<u32>, Option<u32>),
) -> Option<usize> {
    if spec.is_empty() {
        return None;
    }
    let mut all = jobs.all_jobs();
    let spec = spec.strip_prefix('%').unwrap_or(spec);
    let id = match spec.as_bytes().first() {
        None | Some(b'+' | b'%') => markers.0,
        Some(b'-') => markers.1,
        _ => spec.parse::<u32>().ok(),
    };
    if let Some(id) = id {
        return all.position(|j| j.id == id);
    }
    let mut matches = all.enumerate().filter(|(_, j)| job_matches(&j.name, spec));
    let (index, _) = matches.next()?;
    matches.next().is_none().then_some(index)
}

fn warn_job_prefix(command: &str, spec: &str) {
    if !spec.starts_with('%') {
        diagnostic!("{command}: warning: {spec}: job specification requires leading `%'");
    }
}

fn list(session: &mut Session, args: &[String]) -> u8 {
    let prompt = if Jobs::at_prompt(session)
        && unsafe { crate::sys::tcgetpgrp(1) == crate::sys::getpgrp() }
    {
        session.command_number
    } else {
        0
    };
    let jobs = &mut session.jobs;
    let result = list_to(
        jobs,
        args,
        session.posix,
        &mut crate::builtins::stdout_for("jobs"),
        prompt,
    );
    if result != 0 && prompt != 0 {
        for job in &mut jobs.table {
            job.seen_at_prompt = 0;
        }
    }
    result
}

pub(super) fn list_to(
    jobs: &mut Jobs,
    args: &[String],
    posix: bool,
    out: &mut dyn Write,
    prompt: usize,
) -> u8 {
    let mut mode = ' ';
    let mut changed = false;
    let mut filter = ' ';
    let mut args = args;
    while let Some(arg) = crate::builtins::flags::next(&mut args) {
        for flag in arg[1..].chars() {
            match flag {
                'p' | 'l' => mode = flag,
                'n' => changed = true,
                'r' | 's' => filter = flag,
                _ => {
                    diagnostic!("jobs: invalid option: {flag}");
                    return 2;
                }
            }
        }
    }
    let mut status = 0;
    let markers = marked_jobs(&[&jobs.inherited, &jobs.table]);
    let all = if args.is_empty() {
        jobs.inherited.len() + jobs.table.len()
    } else {
        0
    };
    let mut selected = Vec::new();
    for spec in args {
        warn_job_prefix("jobs", spec);
        if let Some(index) = list_position(jobs, spec, markers) {
            selected.push(index);
        } else {
            report_missing("jobs", spec, &[&jobs.inherited, &jobs.table]);
            status = 1;
        }
    }
    for index in (0..all).chain(selected) {
        let inherited = jobs.inherited.len();
        let job = if index < inherited {
            &mut jobs.inherited[index]
        } else {
            &mut jobs.table[index - inherited]
        };
        let id = job.id;
        if (changed && job.listed)
            || (filter == 'r' && !job.active())
            || (filter == 's' && !job.stopped())
        {
            continue;
        }
        let pid = job
            .group
            .unwrap_or_else(|| job.children.iter().find(|p| p.pid > 0).map_or(0, |p| p.pid));
        if mode == 'p' {
            if writeln!(out, "{pid}").is_err() {
                return 1;
            }
            if args.is_empty() && job.foreground_notice {
                if out.flush().is_err() {
                    return 1;
                }
                let state = job.display_state(posix);
                stderr_line!("{state:<26} {}", job.name);
                job.listed = true;
            }
            continue;
        }
        let state = job.display_state(posix);
        let marker = job_marker(id, markers);
        let bg = if job.active() { " &" } else { "" };
        if mode == 'l' {
            let mut previous = None;
            for (stage, child) in job.children.iter().enumerate() {
                let name = job
                    .stage_names
                    .get(stage)
                    .map_or(job.name.as_str(), AsRef::as_ref);
                if child.pid <= 0 {
                    continue;
                }
                let suffix = if stage + 1 == job.children.len() {
                    bg
                } else {
                    ""
                };
                let state = child.long_state(posix);
                let line = if stage == 0 {
                    writeln!(
                        out,
                        "[{id}]{marker} {} {state:<26} {name}{suffix}",
                        child.pid
                    )
                } else if previous.as_ref() == Some(&state) {
                    writeln!(
                        out,
                        "     {}                          | {name}{suffix}",
                        child.pid
                    )
                } else {
                    writeln!(out, "     {} {state:<26} | {name}{suffix}", child.pid)
                };
                previous = Some(state);
                if line.is_err() {
                    return 1;
                }
            }
        } else if job_line(out, job, marker, &state).is_err() {
            return 1;
        }
        if prompt != 0 && (!job.active() || !job.stopped() || mode == 'l') {
            job.seen_at_prompt = prompt;
        }
        job.listed = true;
    }
    jobs.remove_reported();
    if out.flush().is_err() { 1 } else { status }
}

pub fn dispatch(words: &[String], session: &mut Session, last: u8) -> crate::Flow {
    if words[0] == "jobs" && words.get(1).is_some_and(|s| s == "-x") {
        let mut words = words[2..].iter();
        if words.clone().next().is_some_and(|s| s == "--") {
            words.next();
        }
        session.jobs.poll_changes(&mut session.traps);
        let all = || session.jobs.all_jobs();
        let markers = marked_jobs(&[&session.jobs.inherited, &session.jobs.table]);
        let command = crate::parser::SimpleCommand {
            words: words
                .map(|arg| {
                    let job = arg
                        .strip_prefix('%')
                        .and_then(|_| list_position(&session.jobs, arg, markers))
                        .and_then(|index| all().nth(index));
                    let text = job.map_or_else(
                        || arg.clone(),
                        |j| {
                            j.group
                                .unwrap_or_else(|| unsafe { crate::sys::getpgrp() })
                                .to_string()
                        },
                    );
                    crate::word::Word::Literal(text)
                })
                .collect(),
            ..Default::default()
        };
        return crate::execute::run(Box::new([command]), last, false, session)
            .unwrap_or(crate::Flow::Continue(1));
    }
    if words[0] == "wait" {
        let flow = wait_builtin(&words[1..], session, last);
        if session.interactive && crate::interrupted() {
            return crate::Flow::Unwind(signal_status(libc::SIGINT));
        }
        return flow;
    }
    let code = builtin(words, session);
    // A completed kill builtin supplies its own status to EXIT cleanup.
    if words[0] == "kill" && crate::traps::terminating_signal().is_some() {
        crate::Flow::Exit(code)
    } else {
        crate::Flow::Continue(code)
    }
}

pub fn builtin(words: &[String], session: &mut Session) -> u8 {
    let jobs = &mut session.jobs;
    jobs.poll_changes(&mut session.traps);
    if matches!(words[0].as_str(), "fg" | "bg")
        && jobs.controlling()
        && let Some(flag) = words
            .get(1)
            .filter(|s| s.starts_with('-') && s.len() > 1 && *s != "--")
    {
        diagnostic!(
            "{}: -{}: invalid option",
            words[0],
            flag[1..].chars().next().unwrap()
        );
        return 2;
    }
    match words[0].as_str() {
        "kill" => kill(jobs, &words[1..], session.posix),
        "jobs" => list(session, &words[1..]),
        "disown" => jobs.disown(&words[1..]),
        "bg" => {
            if !jobs.controlling() {
                diagnostic!("bg: no job control");
                return 1;
            }
            let mut status = 0;
            let mut out = crate::builtins::stdout_for("bg");
            let operands = if words.get(1).is_some_and(|arg| arg == "--") {
                &words[2..]
            } else {
                &words[1..]
            };
            for spec in operands
                .iter()
                .map(String::as_str)
                .chain(operands.is_empty().then_some("%+"))
            {
                warn_job_prefix("bg", spec);
                let Some(i) = jobs.select_job(spec) else {
                    if operands.is_empty() {
                        diagnostic!("bg: current: no such job");
                    } else {
                        report_missing("bg", spec, &[&jobs.table]);
                    }
                    status = 1;
                    continue;
                };
                let (current, previous) = marked_jobs(&[&jobs.table]);
                let job = &mut jobs.table[i];
                if job.group.is_none() {
                    diagnostic!("bg: job {} started without job control", job.id);
                    status = 1;
                    continue;
                }
                if !job.stopped() {
                    diagnostic!("bg: job {} already in background", job.id);
                    continue;
                }
                if job.resume().is_err() {
                    status = 1;
                    continue;
                }
                session.last_background = job.last_pid();
                let result = if session.posix {
                    writeln!(out, "[{}] {} &", job.id, job.name)
                } else {
                    let marker = job_marker(job.id, (current, previous));
                    writeln!(out, "[{}]{marker} {} &", job.id, job.name)
                };
                if result.is_err() {
                    return 1;
                }
            }
            if out.flush().is_err() { 1 } else { status }
        }
        name => {
            if !jobs.controlling() {
                diagnostic!("{name}: no job control");
                return 1;
            }
            let mut args = &words[1..];
            if args.first().is_some_and(|arg| arg == "--") {
                args = &args[1..];
            }
            let spec = args.first().map_or("%+", String::as_str);
            warn_job_prefix(name, spec);
            let Some(i) = jobs.select_job(spec) else {
                if args.is_empty() {
                    diagnostic!("{name}: current: no such job");
                } else {
                    report_missing(name, spec, &[&jobs.table]);
                }
                return 1;
            };
            if jobs.table[i].group.is_none() {
                diagnostic!(
                    "{name}: job {} started without job control",
                    jobs.table[i].id
                );
                return 1;
            }
            let mut job = jobs.table.remove(i);
            {
                let mut out = crate::builtins::stdout_for("fg");
                let _ = writeln!(out, "{}", job.name).and_then(|_| out.flush());
            }
            let modes = jobs
                .terminal()
                .and_then(|t| terminal_modes(t.fd.as_raw_fd()));
            let r = jobs.foreground(&mut job, true, modes);
            jobs.note_foreground_signal(&mut job);
            if job.stopped() {
                jobs.note_suspended(&job);
                jobs.table.insert(i, job);
                jobs.report_stopped(i);
            } else if job.foreground_notice {
                jobs.table.insert(i, job);
            }
            r.unwrap_or(1)
        }
    }
}
