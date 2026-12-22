mod builtins;
use crate::Session;
use crate::traps::{ChildEvent, signal_status};

// Completed jobs and process substitutions remain available to a later wait by PID.
pub(crate) const MAX_FINISHED_STATUSES: usize = 4096;
use crate::execute::fd::PrivateFile;
pub use builtins::dispatch;
use builtins::*;
use libc::pid_t;
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, RawFd};

#[derive(Clone)]
struct Terminal {
    fd: PrivateFile,
    // The owning shell and the process group to restore after a foreground job.
    shell_group: pid_t,
    original_group: pid_t,
    owner: pid_t,
    interactive: bool,
}

#[derive(Clone, Copy, Default)]
pub struct Launch {
    pub group: Option<pid_t>,
    tty: Option<RawFd>,
    pub background: bool,
    // Startup files, sourced files and traps do not announce their jobs.
    pub(crate) quiet: bool,
    pub single: bool,
    defer_tty: bool,
    shell_modes: Option<libc::termios>,
}

pub(crate) const JOB_SIGNALS: [i32; 5] = [
    libc::SIGTSTP,
    libc::SIGTTIN,
    libc::SIGTTOU,
    libc::SIGINT,
    libc::SIGQUIT,
];

impl Launch {
    pub fn can_spawn_group(self) -> bool {
        if self.tty.is_none() || self.defer_tty {
            return true;
        }
        #[cfg(target_os = "macos")]
        {
            // A blocked SIGCONT would remain pending in the new executable.
            let mut mask = std::mem::MaybeUninit::uninit();
            unsafe {
                crate::sys::sigprocmask(libc::SIG_BLOCK, std::ptr::null(), mask.as_mut_ptr()) == 0
                    && crate::sys::sigismember(mask.as_ptr(), libc::SIGCONT) == 0
            }
        }
        #[cfg(not(target_os = "macos"))]
        false
    }

    #[cfg(target_os = "macos")]
    pub fn spawn_terminal(self) -> Option<RawFd> {
        self.tty.filter(|_| !self.defer_tty)
    }

    #[cfg(target_os = "macos")]
    pub fn resume_spawned(self, pid: pid_t) {
        if let Some(fd) = self.spawn_terminal() {
            // Darwin starts the new image suspended. Give it the terminal
            // before its first instruction, including a read in an initializer.
            // Consume Darwin's synthetic stopped event before sending SIGCONT.
            // WSTOPPED leaves a real exit available to the normal job waiter.
            let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
            loop {
                let result = unsafe {
                    libc::waitid(
                        libc::P_PID,
                        pid as _,
                        &mut info,
                        libc::WSTOPPED | libc::WNOHANG,
                    )
                };
                if result == 0 && info.si_pid == 0 {
                    // The scheduler has not posted the synthetic stop yet. An
                    // intervening exit must remain waitable by the job owner.
                    if unsafe {
                        libc::waitid(
                            libc::P_PID,
                            pid as _,
                            &mut info,
                            libc::WEXITED | libc::WSTOPPED | libc::WNOWAIT,
                        )
                    } == 0
                    {
                        if info.si_code == libc::CLD_STOPPED {
                            continue;
                        }
                        return;
                    }
                } else if result == 0 {
                    break;
                }
                if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                    break;
                }
            }
            give_terminal(fd, self.group.filter(|&g| g != 0).unwrap_or(pid));
            unsafe { libc::kill(pid, libc::SIGCONT) };
        }
    }

    pub fn pipeline_child(self, traps: &mut crate::traps::Traps) {
        if self.group.is_none() && !self.background {
            crate::execute::reset_child_signals();
        }
        self.child(traps);
    }

    pub fn child(self, traps: &mut crate::traps::Traps) {
        if let Some(group) = self.group {
            if !assign_process_group(0, group) {
                unsafe { libc::_exit(1) }
            }
            if let Some(tty) = self.tty.filter(|_| !self.defer_tty) {
                give_terminal(tty, unsafe { crate::sys::getpgrp() });
            }
            crate::traps::reset_caught_signals(&JOB_SIGNALS);
        } else if self.background {
            for sig in [libc::SIGINT, libc::SIGQUIT] {
                traps.ignore_async(sig);
            }
        }
    }

    pub fn parent(&mut self, pid: pid_t) {
        self.record_child(pid);
        if let Some(group) = self.group {
            assign_process_group(pid, group);
        }
    }

    pub fn record_child(&mut self, pid: pid_t) {
        if self.group == Some(0) {
            self.group = Some(pid);
        }
    }
}

fn assign_process_group(pid: pid_t, group: pid_t) -> bool {
    (unsafe { libc::setpgid(pid, group) == 0 }) || group_assignment_raced(pid, group)
}

#[cold]
fn group_assignment_raced(pid: pid_t, group: pid_t) -> bool {
    if io::Error::last_os_error().raw_os_error() != Some(libc::EPERM) {
        return false;
    }
    let leader = if pid == 0 {
        unsafe { libc::getpid() }
    } else {
        pid
    };
    let target = if group == 0 { leader } else { group };
    // Darwin can return EPERM to one caller while the other is creating the
    // same group. Its new membership may not yet be visible to getpgid.
    for attempt in 0..4 {
        let current = unsafe { libc::getpgid(pid) };
        if current == target {
            return true;
        }
        if current < 0 || target != leader {
            return false;
        }
        if attempt < 2 {
            unsafe { libc::sched_yield() };
        } else {
            let delay = libc::timespec {
                tv_sec: 0,
                tv_nsec: 100_000,
            };
            unsafe { libc::nanosleep(&delay, std::ptr::null_mut()) };
        }
        if unsafe { libc::setpgid(pid, group) } == 0 {
            return true;
        }
        if io::Error::last_os_error().raw_os_error() != Some(libc::EPERM) {
            break;
        }
    }
    unsafe { libc::getpgid(pid) == target }
}

fn terminal_modes(fd: RawFd) -> Option<libc::termios> {
    let mut modes = std::mem::MaybeUninit::uninit();
    if unsafe { crate::sys::tcgetattr(fd, modes.as_mut_ptr()) } == 0 {
        Some(unsafe { modes.assume_init() })
    } else {
        None
    }
}

fn give_terminal(fd: RawFd, pgid: pid_t) {
    give_terminal_with_modes(fd, pgid, None);
}

#[cfg(test)]
#[test]
fn group_setup_accepts_only_the_requested_group_after_a_failed_setpgid() {
    let outer_group = unsafe { crate::sys::getpgrp() };
    for (target, expected) in [(0, 0), (outer_group, 1)] {
        let launch = Launch {
            group: Some(target),
            ..Default::default()
        };
        let mut traps = crate::traps::Traps::default();
        let pid = unsafe { libc::fork() };
        assert!(pid >= 0);
        if pid == 0 {
            // A session leader always gets EPERM from setpgid, even for its own group.
            if unsafe { libc::setsid() } < 0 {
                unsafe { libc::_exit(2) }
            }
            launch.child(&mut traps);
            unsafe { libc::_exit(0) }
        }
        assert_eq!(crate::execute::wait(pid).unwrap(), expected);
    }
}

fn give_terminal_with_modes(fd: RawFd, pgid: pid_t, modes: Option<&libc::termios>) {
    // The shell is temporarily in the background when it takes the terminal back.
    unsafe {
        let mut block = std::mem::zeroed();
        crate::sys::sigemptyset(&mut block);
        crate::sys::sigaddset(&mut block, libc::SIGTTOU);
        let Ok(_mask) = crate::traps::SignalMask::block(&block) else {
            return;
        };
        while crate::sys::tcsetpgrp(fd, pgid) < 0 {
            if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                return;
            }
        }
        if let Some(modes) = modes {
            while crate::sys::tcsetattr(fd, libc::TCSANOW, modes) < 0
                && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted
            {}
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Running,
    Stopped(u8),
    Done(u8),
}
#[derive(Clone)]
struct Process {
    pid: pid_t,
    wait_consumed: bool,
    signal: Option<i32>,
    state: State,
}
#[derive(Clone)]
struct Job {
    id: u32,
    foreground_notice: bool,
    seen_at_prompt: usize,
    stopped_at: u64,
    was_stopped: bool,
    completed_at: Option<u64>,
    group: Option<pid_t>,
    children: Vec<Process>,
    name: String,
    stage_names: Box<[Box<str>]>,
    pipefail: bool,
    modes: Option<libc::termios>,
    signaled: bool,
    listed: bool,
    nohup: bool,
}

fn signal_description(signal: i32) -> Option<String> {
    let description = unsafe { libc::strsignal(signal) };
    (!description.is_null()).then(|| {
        unsafe { std::ffi::CStr::from_ptr(description) }
            .to_string_lossy()
            .into_owned()
    })
}

impl Process {
    fn long_state(&self, posix: bool) -> String {
        match self.state {
            State::Running => "Running".into(),
            State::Stopped(code) => {
                signal_description(i32::from(code) - 128).unwrap_or_else(|| "Stopped".into())
            }
            State::Done(code) => {
                self.signal
                    .and_then(signal_description)
                    .unwrap_or_else(|| match code {
                        0 => "Done".into(),
                        _ if posix => format!("Done({code})"),
                        _ => format!("Exit {code}"),
                    })
            }
        }
    }
}

fn next_job_event() -> u64 {
    thread_local! { static GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) }; }
    let generation = GENERATION.get() + 1;
    GENERATION.set(generation);
    generation
}

impl Job {
    fn hangup(&self) {
        if self.nohup {
            return;
        }
        let send = |target, stopped| unsafe {
            libc::kill(target, libc::SIGHUP);
            if stopped {
                libc::kill(target, libc::SIGCONT);
            }
        };
        if let Some(group) = self.group {
            if !self.complete() {
                send(-group, self.stopped());
            }
        } else {
            for child in &self.children {
                if child.pid > 0 && !matches!(child.state, State::Done(_)) {
                    send(child.pid, matches!(child.state, State::Stopped(_)));
                }
            }
        }
    }
    #[inline(never)]
    fn complete(&self) -> bool {
        self.children
            .iter()
            .all(|p| matches!(p.state, State::Done(_)))
    }

    #[inline(never)]
    fn active(&self) -> bool {
        self.children.iter().any(|p| p.state == State::Running)
    }
    #[inline(never)]
    fn stopped(&self) -> bool {
        self.children
            .iter()
            .any(|p| matches!(p.state, State::Stopped(_)))
    }
    fn display_state(&self, posix: bool) -> std::borrow::Cow<'static, str> {
        if self.active() {
            return "Running".into();
        }
        if let Some(code) = self.children.iter().rev().find_map(|p| match p.state {
            State::Stopped(code) => Some(code),
            _ => None,
        }) {
            if posix
                && let Some((name, _)) =
                    crate::traps::signals().find(|(_, sig)| signal_status(*sig) == code)
            {
                return format!("Stopped(SIG{name})").into();
            }
            return "Stopped".into();
        }
        if let Some(reason) = self
            .children
            .last()
            .and_then(|child| child.signal)
            .and_then(signal_description)
        {
            return reason.into();
        }
        match self.status() {
            0 => "Done".into(),
            code if posix => format!("Done({code})").into(),
            code => format!("Exit {code}").into(),
        }
    }

    #[inline(never)]
    fn last_pid(&self) -> Option<pid_t> {
        self.children
            .iter()
            .rev()
            .find(|p| p.pid > 0)
            .map(|p| p.pid)
    }

    #[inline(never)]
    fn status(&self) -> u8 {
        for p in self.children.iter().rev() {
            match p.state {
                State::Stopped(code) => return code,
                State::Done(code) if !self.pipefail || code != 0 => return code,
                _ => {}
            }
        }
        0
    }
    fn update(&mut self, pid: pid_t, event: ChildEvent, generation: u64) {
        crate::traps::job_changed();
        if let Some(p) = self.children.iter_mut().find(|p| p.pid == pid) {
            self.seen_at_prompt = 0;
            self.listed = false;
            self.was_stopped |= matches!(event, ChildEvent::Stopped(_));
            p.state = match event {
                ChildEvent::Stopped(signal) => State::Stopped(signal_status(signal)),
                ChildEvent::Continued => State::Running,
                ChildEvent::Signaled(signal) => {
                    self.signaled = true;
                    p.signal = Some(signal);
                    State::Done(signal_status(signal))
                }
                ChildEvent::Exited(code) => State::Done(code),
            };
            if matches!(event, ChildEvent::Continued) || self.stopped_at != 0 && !self.stopped() {
                self.stopped_at = 0;
            } else if self.stopped_at == 0
                && (matches!(event, ChildEvent::Stopped(_)) || self.children.len() > 1)
                && !self.active()
                && self.stopped()
            {
                self.stopped_at = next_job_event();
            }
            if matches!(event, ChildEvent::Exited(_) | ChildEvent::Signaled(_)) && self.complete() {
                self.completed_at = Some(generation);
            }
        }
    }
    fn wait(
        &mut self,
        mask: Option<&crate::traps::WaitMask>,
        force: bool,
        foreground_tty: bool,
    ) -> io::Result<Option<u8>> {
        let mut group = self.group;
        while if force {
            !self.complete()
        } else {
            self.active()
        } {
            if foreground_tty && crate::traps::hanging_up() {
                self.hangup();
                return Ok(Some(crate::traps::signal_status(libc::SIGHUP)));
            }
            if let Some(code) = mask.and_then(crate::traps::WaitMask::interrupt_status) {
                return Ok(Some(code));
            }
            let Some(pid) = group.map(|g| -g).or_else(|| {
                self.children
                    .iter()
                    .find(|p| {
                        p.state == State::Running || (force && matches!(p.state, State::Stopped(_)))
                    })
                    .map(|p| p.pid)
            }) else {
                break;
            };
            let mut status = 0;
            let flags =
                libc::WUNTRACED | libc::WCONTINUED | if mask.is_some() { libc::WNOHANG } else { 0 };
            let got = crate::traps::waitpid(pid, &mut status, flags);
            if got == 0
                && let Some(mask) = mask
            {
                mask.suspend();
                continue;
            }
            if got < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                if e.raw_os_error() == Some(libc::ECHILD) {
                    if group.take().is_none() {
                        self.update(pid, ChildEvent::Exited(127), next_job_event());
                    }
                    continue;
                }
                return Err(e);
            }
            self.update(got, ChildEvent::decode(status), next_job_event());
        }
        Ok(None)
    }
    fn resume(&mut self) -> io::Result<()> {
        if let Some(group) = self.group
            && unsafe { libc::kill(-group, libc::SIGCONT) } < 0
        {
            return Err(io::Error::last_os_error());
        }
        self.seen_at_prompt = 0;
        self.stopped_at = 0;
        for p in &mut self.children {
            if matches!(p.state, State::Stopped(_)) {
                p.state = State::Running;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Default)]
pub struct Jobs {
    pub monitor: bool,
    pub(crate) inherited_monitor: bool,
    pub notify: bool,
    pub(crate) posix_interactive: bool,
    pub(crate) running_prompt_hook: bool,
    exit_warning: Option<usize>,
    pub(crate) prompt_command: Option<crate::parser::Location>,
    last_poll: Option<usize>,
    // Job IDs are ordered even when wait or disown removes older entries.
    first_unreaped: Option<u32>,
    pub(crate) foreground_interrupted: bool,
    // Ctrl-Z stopped the job. Set only with foreground_interrupted, so that
    // the check after each command stays a single one.
    pub(crate) foreground_suspended: bool,
    pub(crate) quiet: bool,
    pub(crate) waiting_lastpipe: bool,
    tty: Option<Terminal>,
    table: Vec<Job>,
    detached: Vec<pid_t>,
    inherited: Vec<Job>,
    // Bash keeps completed background statuses available to wait by PID.
    // The flag records a wait -n delivery, independently of a numeric wait.
    finished: std::collections::VecDeque<(pid_t, u8, bool)>,
}

#[cfg(test)]
#[test]
fn script_job_compaction_preserves_live_jobs_and_recent_wait_statuses() {
    let mut jobs = Jobs::default();
    let count = 2 * MAX_FINISHED_STATUSES as pid_t;
    for pid in 1..=count {
        let state = match pid {
            1 => State::Running,
            2 => State::Stopped(147),
            _ => State::Done(7),
        };
        jobs.table.push(Job {
            id: pid as u32,
            foreground_notice: false,
            seen_at_prompt: 0,
            stopped_at: 0,
            was_stopped: false,
            completed_at: None,
            group: None,
            children: vec![Process {
                wait_consumed: false,
                pid,
                signal: None,
                state,
            }],
            name: String::new(),
            stage_names: Box::default(),
            pipefail: false,
            modes: None,
            signaled: false,
            listed: false,
            nohup: false,
        });
    }
    jobs.trim_completed(Some(3));
    assert_eq!(jobs.table.len(), MAX_FINISHED_STATUSES + 2);
    assert_eq!(jobs.table[0].last_pid(), Some(1));
    assert_eq!(jobs.table[1].last_pid(), Some(2));
    assert_eq!(jobs.table[2].last_pid(), Some(3));
    assert_eq!(jobs.table.last().unwrap().last_pid(), Some(count));
    assert_eq!(jobs.finished.front(), Some(&(4, 7, false)));
}

impl Jobs {
    pub(crate) fn controlling(&self) -> bool {
        self.monitor && !self.inherited_monitor
    }
    fn all_jobs(&self) -> impl DoubleEndedIterator<Item = &Job> + Clone {
        self.inherited.iter().chain(&self.table)
    }

    // Only a separate command submitted at the interactive prompt can
    // acknowledge a listing. A trap may retain its caller's current_command.
    pub(crate) fn at_prompt(session: &Session) -> bool {
        session.interactive
            && session.subshell_depth == 0
            && !session.traps.in_action()
            && !session.jobs.running_prompt_hook
            && !session.completions.in_callback()
            && session
                .jobs
                .prompt_command
                .as_ref()
                .zip(session.current_command.as_ref())
                .is_some_and(|(source, current)| {
                    std::rc::Rc::ptr_eq(source.full_source(), current.full_source())
                        && source.range() == current.range()
                })
    }

    pub(crate) fn defer_exit(
        &mut self,
        check_running: bool,
        command: usize,
        posix: bool,
        explicit: bool,
        at_prompt: bool,
    ) -> bool {
        if self.table.is_empty()
            || self
                .exit_warning
                .is_some_and(|n| command.wrapping_sub(n) <= usize::from(explicit))
        {
            return false;
        }
        self.poll();
        let previous = command.saturating_sub(usize::from(explicit));
        let unseen = |job: &&Job| !at_prompt || previous == 0 || job.seen_at_prompt != previous;
        if self.table.iter().filter(unseen).any(Job::stopped) {
            stderr_line!("There are stopped jobs.");
        } else if check_running && self.table.iter().filter(unseen).any(Job::active) {
            stderr_line!("There are running jobs.");
        } else {
            return false;
        }
        self.exit_warning = Some(command);
        if check_running {
            list_to(self, &[], posix, &mut io::stderr().lock(), 0);
        }
        true
    }

    pub(crate) fn count(&self) -> usize {
        self.table.len() + self.inherited.len()
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.table.is_empty() && self.inherited.is_empty()
    }

    pub fn init(&mut self, interactive: bool) -> bool {
        if self.tty.is_some() {
            return true;
        }
        let old = unsafe { crate::sys::getpgrp() };
        let fd = if unsafe { crate::sys::isatty(libc::STDERR_FILENO) } == 1 {
            PrivateFile::duplicate(io::stderr().as_fd())
        } else {
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/tty")
                .and_then(PrivateFile::new)
        };
        let Ok(fd) = fd else { return false };
        let mut stops = 0;
        loop {
            let foreground = unsafe { crate::sys::tcgetpgrp(fd.as_raw_fd()) };
            if foreground == old {
                break;
            }
            // Noninteractive callers keep running without controlling a tty.
            // Bound retries for an orphaned group or a blocked SIGTTIN.
            if !interactive
                || foreground < 0
                || stops == 16
                || crate::traps::stop_for_terminal().is_err()
            {
                return false;
            }
            stops += 1;
        }
        let owner = unsafe { libc::getpid() };
        let shell_group = if interactive { owner } else { old };
        if old != shell_group {
            if unsafe { libc::setpgid(0, 0) } < 0 {
                return false;
            }
            give_terminal(fd.as_raw_fd(), owner);
        }
        // A caught disposition becomes default on exec. Preserve a signal
        // explicitly ignored by our parent across child process creation.
        extern "C" fn stay_running(_: i32) {}
        for sig in [libc::SIGTSTP, libc::SIGTTIN, libc::SIGTTOU] {
            if crate::traps::disposition(sig).is_ok_and(|old| old.sa_sigaction != libc::SIG_IGN) {
                unsafe {
                    libc::signal(sig, stay_running as *const () as usize);
                }
            }
        }
        self.tty = Some(Terminal {
            fd,
            owner,
            shell_group,
            original_group: old,
            interactive,
        });
        true
    }
    fn terminal(&self) -> Option<&Terminal> {
        self.tty
            .as_ref()
            .filter(|t| t.owner == unsafe { libc::getpid() })
    }
    pub fn launch(&self, background: bool, single: bool) -> Launch {
        let tty = self.terminal().filter(|_| self.controlling());
        let foreground_fd = tty.filter(|_| !background).map(|t| t.fd.as_raw_fd());
        Launch {
            group: self.controlling().then_some(0),
            tty: foreground_fd,
            defer_tty: single && foreground_fd.is_some() && crate::editor::preview::can_wait(),
            shell_modes: foreground_fd.and_then(terminal_modes),
            background,
            quiet: false,
            single,
        }
    }
    // A command substitution or foreground pipeline builtin may list its
    // parent's jobs, but cannot reap children owned by the parent process.
    // Skip the per-child scan unless SIGCHLD reported a change since the last one.
    pub fn refresh_snapshot(&mut self, traps: &mut crate::traps::Traps) {
        self.poll_changes(traps);
    }

    pub fn forked(&mut self, list_parent: bool) {
        if list_parent {
            self.inherited.append(&mut self.table);
        } else {
            self.inherited.clear();
        }
        if self.tty.is_some() {
            crate::traps::reset_caught_signals(&[libc::SIGTSTP, libc::SIGTTIN, libc::SIGTTOU]);
        }
        self.tty = None;
        self.running_prompt_hook = false;
        self.posix_interactive = false;
        self.foreground_interrupted = false;
        self.foreground_suspended = false;
        self.inherited_monitor = self.monitor;
        self.table.clear();
        self.first_unreaped = None;
        self.detached.clear();
        self.finished.clear();
    }
    pub(crate) fn restore_initial_group(&self) -> bool {
        if let Some(tty) = self.terminal()
            && tty.shell_group != tty.original_group
            && unsafe {
                crate::sys::getpgrp() == tty.shell_group
                    && crate::sys::tcgetpgrp(tty.fd.as_raw_fd()) == tty.shell_group
            }
            && unsafe { libc::setpgid(0, tty.original_group) } == 0
        {
            give_terminal(tty.fd.as_raw_fd(), tty.original_group);
            return true;
        }
        false
    }

    pub(crate) fn resume_after_failed_exec(&mut self) {
        // exec can temporarily redirect stderr to a different terminal. The
        // close-on-exec descriptor still identifies our controlling terminal.
        if let Some(tty) = self.terminal() {
            let fd = tty.fd.as_raw_fd();
            if unsafe { crate::sys::tcgetpgrp(fd) == tty.original_group }
                && unsafe { libc::setpgid(0, tty.shell_group) } == 0
            {
                give_terminal(fd, tty.shell_group);
                if unsafe { crate::sys::tcgetpgrp(fd) == tty.shell_group } {
                    return;
                }
            }
        }
        self.tty = None;
        self.monitor = false;
    }

    pub(crate) fn detach_started(&mut self, pids: impl Iterator<Item = pid_t>) {
        // A later segment's setup can fail after earlier processes have begun.
        // Keep reaping those children without waiting for a stopped process.
        let start = self.detached.len();
        self.detached.extend(pids);
        crate::traps::note_action_children(self.detached[start..].iter().copied());
        self.last_poll = None;
    }
    pub fn restore(&self) {
        if let Some(t) = self.terminal() {
            give_terminal(t.fd.as_raw_fd(), t.shell_group);
        }
    }

    pub fn finish(
        &mut self,
        launch: Launch,
        stages: Vec<Result<pid_t, u8>>,
        name: String,
        stage_names: Box<[Box<str>]>,
        pipefail: bool,
        statuses: &mut crate::session::PipelineStatus,
    ) -> io::Result<(u8, Option<pid_t>)> {
        let children = stages
            .into_iter()
            .map(|s| match s {
                Ok(pid) => Process {
                    wait_consumed: false,
                    signal: None,
                    pid,
                    state: State::Running,
                },
                Err(code) => Process {
                    wait_consumed: false,
                    signal: None,
                    pid: 0,
                    state: State::Done(code),
                },
            })
            .collect();
        let mut job = Job {
            id: 0,
            foreground_notice: false,
            seen_at_prompt: 0,
            stopped_at: 0,
            was_stopped: false,
            completed_at: None,
            group: launch.group.filter(|g| *g != 0),
            children,
            name,
            stage_names,
            pipefail,
            modes: None,
            signaled: false,
            listed: false,
            nohup: false,
        };
        let last = job.last_pid();
        if launch.background {
            let id = self.store(job);
            if !self.quiet
                && !launch.quiet
                && !self.running_prompt_hook
                && self.terminal().is_some_and(|t| t.interactive)
            {
                stderr_line!("[{id}] {}", last.unwrap_or(0));
            }
            Ok((0, last))
        } else {
            if launch.defer_tty
                && job.children.len() == 1
                && job.active()
                && let Some(pid) = job.group
                && let Ok(status) = crate::editor::preview::wait_child(pid)
            {
                let event = ChildEvent::decode(status);
                if matches!(event, ChildEvent::Stopped(libc::SIGTTIN | libc::SIGTTOU)) {
                    if let Some(t) = self.terminal() {
                        give_terminal(t.fd.as_raw_fd(), pid);
                    }
                    unsafe {
                        libc::kill(-pid, libc::SIGCONT);
                    }
                } else {
                    job.update(pid, event, next_job_event());
                }
            }
            let code = if !launch.defer_tty || !job.complete() {
                self.foreground(&mut job, false, launch.shell_modes)?
            } else {
                job.status()
            };
            statuses.clear();
            for child in &job.children {
                if let State::Stopped(code) | State::Done(code) = child.state {
                    statuses.push(code);
                }
            }
            self.note_foreground_signal(&mut job);
            if job.stopped() {
                self.note_suspended(&job);
                self.store(job);
                self.report_stopped(self.table.len() - 1);
            } else if job.foreground_notice {
                self.store(job);
            }
            Ok((code, None))
        }
    }
    fn note_suspended(&mut self, job: &Job) {
        let ctrl_z = signal_status(libc::SIGTSTP);
        // A later stage may have exited normally, even with status 128 + SIGTSTP.
        if self.terminal().is_some_and(|t| t.interactive)
            && job
                .children
                .iter()
                .any(|p| p.state == State::Stopped(ctrl_z))
        {
            self.foreground_interrupted = true;
            self.foreground_suspended = true;
        }
    }
    fn report_stopped(&mut self, index: usize) {
        if !self.quiet {
            let markers = marked_jobs(&[&self.table]);
            let job = &mut self.table[index];
            let mut out = io::stderr().lock();
            if self.tty.is_some() {
                let _ = writeln!(out);
            }
            let _ = job_line(&mut out, job, job_marker(job.id, markers), "Stopped");
            job.listed = true;
        }
    }
    fn note_foreground_signal(&mut self, job: &mut Job) {
        if !job.signaled || job.stopped() {
            return;
        }
        // A foreground process group owns the terminal during the wait. The
        // shell does not receive the keystroke itself. Use waitpid's signal
        // information so an explicit exit status of 130 remains an ordinary exit.
        if self.tty.is_some()
            && job
                .children
                .iter()
                .any(|child| child.signal == Some(libc::SIGINT))
        {
            self.foreground_interrupted = true;
            if !self.quiet
                && let Some(tty) = self.terminal()
            {
                let echo = terminal_modes(tty.fd.as_raw_fd())
                    .is_some_and(|mode| mode.c_lflag & libc::ECHO != 0);
                if echo {
                    let _ = io::stderr().write_all(b"\n");
                }
            }
        }
        if let Some(sig) = job.children.last().and_then(|c| c.signal) {
            if self.posix_interactive
                && self.monitor
                && !self.notify
                && !self.running_prompt_hook
                && !matches!(sig, libc::SIGINT | libc::SIGPIPE)
            {
                job.foreground_notice = true;
            } else {
                self.report_signal(sig, &job.name);
            }
        }
    }

    pub(crate) fn report_signal(&self, signal: i32, command: &str) {
        if !self.quiet
            && !self.waiting_lastpipe
            && !matches!(signal, libc::SIGINT | libc::SIGPIPE)
            && let Some(reason) = signal_description(signal)
        {
            stderr_line!("{reason:<26} {command}");
        }
    }

    fn remove_reported(&mut self) {
        self.remove_completed(false);
    }

    pub(crate) fn remove_completed(&mut self, quiet_prompt: bool) {
        for job in self
            .table
            .extract_if(.., |job| (quiet_prompt || job.listed) && job.complete())
        {
            if !job.foreground_notice {
                Self::save_status(&mut self.finished, &job, false);
            }
        }
        crate::session::trim_vec(&mut self.table);
    }

    fn remember(&mut self, job: &Job, consumed: bool) {
        Self::save_status(&mut self.finished, job, consumed);
    }

    fn save_status(
        finished: &mut std::collections::VecDeque<(pid_t, u8, bool)>,
        job: &Job,
        consumed: bool,
    ) {
        let last = job.last_pid();
        for process in &job.children {
            if process.pid <= 0 || process.wait_consumed {
                continue;
            }
            let status = if Some(process.pid) == last {
                job.status()
            } else if let State::Done(code) = process.state {
                code
            } else {
                continue;
            };
            if finished.len() == MAX_FINISHED_STATUSES {
                finished.pop_front();
            }
            finished.push_back((process.pid, status, consumed));
        }
    }

    fn store(&mut self, mut job: Job) -> u32 {
        // New IDs follow both tables. Waiting and disowning preserve their order.
        let id = self.all_jobs().next_back().map_or(1, |last| last.id + 1);
        job.id = id;
        self.first_unreaped = Some(self.first_unreaped.map_or(id, |old| old.min(id)));
        crate::traps::note_action_children(
            job.children
                .iter()
                .filter(|p| p.pid > 0 && !matches!(p.state, State::Done(_)))
                .map(|p| p.pid),
        );
        self.table.push(job);
        self.last_poll = None;
        crate::traps::job_changed();
        id
    }
    fn foreground(
        &self,
        job: &mut Job,
        resume: bool,
        original: Option<libc::termios>,
    ) -> io::Result<u8> {
        let tty = self.terminal();
        if let (Some(t), Some(group)) = (tty, job.group) {
            // Changing terminal modes after handoff can stop the shell with
            // SIGTTOU. Keep the signal blocked through both operations.
            give_terminal_with_modes(t.fd.as_raw_fd(), group, job.modes.as_ref());
        }
        let result = (|| {
            if resume && let Err(e) = job.resume() {
                // TERM + CONT may have removed the group between poll and
                // handoff. Collect the exit instead of retaining a stale stop.
                // Darwin reports EPERM once every process in the group is
                // exiting. Each still accepts signal 0, unlike a live process
                // that belongs to another user.
                let exiting = match e.raw_os_error() {
                    Some(libc::ESRCH) => true,
                    Some(libc::EPERM) => job
                        .children
                        .iter()
                        .filter(|p| matches!(p.state, State::Stopped(_)))
                        .all(|p| unsafe { libc::kill(p.pid, 0) } == 0),
                    _ => false,
                };
                if !exiting {
                    return Err(e);
                }
                for child in &mut job.children {
                    if matches!(child.state, State::Stopped(_)) {
                        child.state = State::Running;
                    }
                }
            }
            job.wait(None, false, tty.is_some())
        })();
        if let Some(t) = tty {
            self.restore();
            if job.stopped() {
                job.modes = terminal_modes(t.fd.as_raw_fd());
            }
            // A successful stty command intentionally changes the next prompt.
            // Suspended or interrupted full-screen programs often leave raw mode on.
            if (resume || job.stopped() || job.signaled || result.is_err())
                && let Some(modes) = original
            {
                unsafe {
                    crate::sys::tcsetattr(t.fd.as_raw_fd(), libc::TCSANOW, &modes);
                }
            }
        }
        result.map(|interrupt| interrupt.unwrap_or_else(|| job.status()))
    }
    pub fn completion_names(&mut self, action: &str, prefix: &str) -> Vec<String> {
        self.poll();
        self.inherited
            .iter()
            .chain(&self.table)
            .filter(|job| match action {
                "running" => job.active() && !job.stopped(),
                "stopped" => job.stopped(),
                _ => true,
            })
            .filter_map(|job| job.name.split_whitespace().next())
            .filter(|name| name.starts_with(prefix))
            .map(str::to_owned)
            .collect()
    }

    pub fn hangup(&self) {
        for job in &self.table {
            job.hangup();
        }
    }

    // Bash ends jobs that are still stopped when an interactive shell exits.
    pub(crate) fn end_stopped(&mut self) {
        // An EXIT trap may have sent SIGCONT before SIGCHLD was delivered.
        self.poll();
        for job in self
            .table
            .iter()
            .filter(|job| !job.active() && job.stopped())
        {
            if let Some(group) = job.group {
                unsafe {
                    libc::kill(-group, libc::SIGTERM);
                    libc::kill(-group, libc::SIGCONT);
                }
            }
        }
    }

    fn disown(&mut self, args: &[String]) -> u8 {
        let (mut all, mut running, mut nohup) = (false, false, false);
        let mut specs = args;
        while let Some(option) = crate::builtins::flags::next(&mut specs) {
            for flag in option[1..].chars() {
                match flag {
                    'a' => all = true,
                    'r' => running = true,
                    'h' => nohup = true,
                    _ => {
                        diagnostic!("disown: invalid option {option}");
                        return 2;
                    }
                }
            }
        }
        if specs.is_empty() && (all || running) {
            for i in (0..self.table.len()).rev() {
                if !running || self.table[i].active() {
                    self.detach(i, nohup, false);
                }
            }
            return 0;
        }
        let mut status = 0;
        for spec in specs
            .iter()
            .map(String::as_str)
            .chain(specs.is_empty().then_some("%+"))
        {
            if let Some(i) = self.select(spec, crate::builtins::integer_in_range(spec)) {
                self.detach(i, nohup, true);
            } else {
                if specs.is_empty() {
                    diagnostic!("disown: current: no such job");
                } else {
                    report_missing("disown", spec, &[&self.table]);
                }
                status = 1;
            }
        }
        status
    }

    fn detach(&mut self, index: usize, nohup: bool, keep_status: bool) {
        if nohup {
            self.table[index].nohup = true;
            return;
        }
        let job = self.table.remove(index);
        // A targeted disown retains the last known pipeline status for wait PID.
        if keep_status {
            self.remember(&job, false);
        }
        self.detached.extend(
            job.children
                .into_iter()
                .filter(|p| p.pid > 0 && !matches!(p.state, State::Done(_)))
                .map(|p| p.pid),
        );
    }

    pub(crate) fn has_live_pid(&self, pid: pid_t) -> bool {
        self.detached.contains(&pid)
            || self.table.iter().chain(&self.inherited).any(|job| {
                job.children
                    .iter()
                    .any(|child| child.pid == pid && !matches!(child.state, State::Done(_)))
            })
    }

    pub(crate) fn has_children(&self) -> bool {
        !self.detached.is_empty() || self.first_unreaped.is_some() && !self.table.is_empty()
    }

    pub(crate) fn awaiting_notification(&self) -> bool {
        self.monitor && self.table.iter().any(|job| !job.listed || !job.complete())
    }

    pub(crate) fn has_notification(&self) -> bool {
        self.table.iter().any(|job| !job.active() && !job.listed)
    }

    pub(crate) fn report_changes(&mut self, posix: bool) {
        let markers = marked_jobs(&[&self.table]);
        for job in &mut self.table {
            if !job.active() && !job.listed {
                let state = job.display_state(posix);
                if job.foreground_notice {
                    stderr_line!("{state:<26} {}", job.name);
                } else {
                    let _ = job_line(
                        &mut io::stderr().lock(),
                        job,
                        job_marker(job.id, markers),
                        &state,
                    );
                }
                job.listed = true;
            }
        }
        self.remove_reported();
    }

    pub(crate) fn poll_changes(&mut self, traps: &mut crate::traps::Traps) -> bool {
        if self.table.is_empty() && self.detached.is_empty() {
            return false;
        }
        let generation = traps.child_generation();
        if generation.is_some() && generation == self.last_poll {
            return false;
        }
        self.last_poll = generation;
        self.poll();
        true
    }

    pub(crate) fn reap_jobs(&mut self, traps: &mut crate::traps::Traps, last: Option<pid_t>) {
        if self.poll_changes(traps) && self.table.len() >= 2 * MAX_FINISHED_STATUSES {
            self.trim_completed(last);
        }
    }

    fn trim_completed(&mut self, last: Option<pid_t>) {
        // Scripts may never list jobs. Keep recent listings and the last
        // asynchronous PID, then retain only the wait status of older jobs.
        let mut excess = self
            .table
            .iter()
            .filter(|job| job.complete())
            .count()
            .saturating_sub(MAX_FINISHED_STATUSES);
        for job in self.table.extract_if(.., |job| {
            if excess == 0 || !job.complete() || last.is_some() && job.last_pid() == last {
                return false;
            }
            excess -= 1;
            true
        }) {
            if !job.foreground_notice {
                Self::save_status(&mut self.finished, &job, false);
            }
        }
    }
    pub fn poll(&mut self) {
        self.poll_with_watch(crate::traps::ChildWatch::Background);
    }

    pub(crate) fn poll_with_watch(&mut self, watch: crate::traps::ChildWatch) {
        let mut generation = None;
        if !self.detached.is_empty() || self.first_unreaped.is_some() {
            let mut prev_pid = None;
            loop {
                match crate::traps::pending_child() {
                    Ok(None) => return,
                    // Consume only registered PIDs: a lastpipe callback can run while
                    // an earlier stage still belongs to its enclosing pipeline.
                    Ok(Some(pid)) if self.table.len() > 2 && prev_pid != Some(pid) => {
                        prev_pid = Some(pid);
                        if let Some(pos) = self.detached.iter().position(|&p| p == pid) {
                            let result = crate::traps::ChildWatch::Background.waitpid(
                                pid,
                                &mut 0,
                                libc::WNOHANG,
                            );
                            if result > 0
                                || result < 0
                                    && io::Error::last_os_error().kind()
                                        != io::ErrorKind::Interrupted
                            {
                                self.detached.swap_remove(pos);
                                crate::session::trim_vec(&mut self.detached);
                                continue;
                            }
                            break;
                        }
                        if let Some(first) = self.first_unreaped {
                            let start = self.table.partition_point(|job| job.id < first);
                            if let Some(offset) = self.table[start..].iter().rposition(|job| {
                                job.children.iter().any(|child| {
                                    child.pid == pid && !matches!(child.state, State::Done(_))
                                })
                            }) {
                                let idx = start + offset;
                                Self::poll_job(&mut self.table[idx], watch, &mut generation);
                                if idx == start && self.table[idx].complete() {
                                    self.first_unreaped = self.table[idx + 1..]
                                        .iter()
                                        .find(|job| !job.complete())
                                        .map(|job| job.id);
                                }
                                continue;
                            }
                        }
                        break;
                    }
                    _ => break,
                }
            }
        }
        self.detached.retain(|pid| {
            let result = crate::traps::ChildWatch::Background.waitpid(*pid, &mut 0, libc::WNOHANG);
            result == 0
                || result < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted
        });
        crate::session::trim_vec(&mut self.detached);
        let Some(first) = self.first_unreaped.take() else {
            return;
        };
        let start = self.table.partition_point(|job| job.id < first);
        for job in &mut self.table[start..] {
            Self::poll_job(job, watch, &mut generation);
            if self.first_unreaped.is_none() && !job.complete() {
                self.first_unreaped = Some(job.id);
            }
        }
    }

    // Collect pending state changes for one job's children.
    pub(crate) fn poll_one(&mut self, index: usize, watch: crate::traps::ChildWatch) {
        Self::poll_job(&mut self.table[index], watch, &mut None);
    }

    fn poll_job(job: &mut Job, watch: crate::traps::ChildWatch, generation: &mut Option<u64>) {
        let watch = match watch {
            crate::traps::ChildWatch::ExceptJob(id) if id == job.id => {
                crate::traps::ChildWatch::Direct
            }
            crate::traps::ChildWatch::BareWait(_) => crate::traps::ChildWatch::Direct,
            other => other,
        };
        for i in 0..job.children.len() {
            let p = &job.children[i];
            if matches!(p.state, State::Done(_)) {
                continue;
            }
            let mut status = 0;
            let got = watch.waitpid(
                p.pid,
                &mut status,
                libc::WNOHANG | libc::WUNTRACED | libc::WCONTINUED,
            );
            if got > 0 {
                job.update(
                    got,
                    ChildEvent::decode(status),
                    *generation.get_or_insert_with(next_job_event),
                );
            } else if got < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD) {
                // No further status can arrive for an already reaped child.
                job.update(
                    p.pid,
                    ChildEvent::Exited(127),
                    *generation.get_or_insert_with(next_job_event),
                );
            }
        }
    }
    fn select_job(&self, spec: &str) -> Option<usize> {
        if let Ok(id) = spec.parse::<u32>() {
            self.table.iter().position(|j| j.id == id)
        } else {
            self.select(spec, None)
        }
    }
    fn select(&self, spec: &str, pid: Option<pid_t>) -> Option<usize> {
        match spec {
            s if s == "%" || matches!(s.as_bytes(), [b'%', b'+' | b'%' | b'-', ..]) => {
                let (current, previous) = marked_jobs(&[&self.table]);
                let id = if spec.starts_with("%-") {
                    previous
                } else {
                    current
                }?;
                self.table.iter().position(|job| job.id == id)
            }
            s if s.starts_with('%') => {
                let name = &s[1..];
                if let Ok(id) = name.parse::<u32>() {
                    return self.table.iter().position(|j| j.id == id);
                }
                let mut hits = self
                    .table
                    .iter()
                    .enumerate()
                    .filter(|(_, job)| job_matches(&job.name, name));
                let (i, _) = hits.next()?;
                hits.next().is_none().then_some(i)
            }
            _ => {
                let pid = pid.filter(|&pid| pid > 0)?;
                self.table
                    .iter()
                    .position(|j| j.children.iter().any(|p| p.pid == pid))
            }
        }
    }
}
