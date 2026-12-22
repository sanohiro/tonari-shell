mod signals;
pub(crate) use signals::{number, print_signal_table, signals};
mod wait_mask;
pub(crate) const fn signal_status(signal: i32) -> u8 {
    (128 + signal) as u8
}
use wait_mask::is_os_signal;
pub(crate) use wait_mask::{SignalMask, WaitMask, pselect_input, wait_readable};
// A signal handler can run while Rust holds allocator and I/O locks. It only
// records pending events. The interpreter executes shell code at a command boundary.
use crate::{Flow, Session};
use std::cell::Cell;
use std::io::{self, Write};
use std::sync::atomic::{
    AtomicBool, AtomicI32, AtomicU8, AtomicU64, AtomicUsize, Ordering::Relaxed,
};

static TERMINATING: AtomicI32 = AtomicI32::new(0);
extern "C" fn terminate(sig: i32) {
    let _ = TERMINATING.compare_exchange(0, sig, Relaxed, Relaxed);
}

// Terminal readers release their modes before dispatching a pending signal.
// The handler only wakes the normal input loop, where redelivery and (for
// TSTP) re-entry after continuation take place outside signal context.
const TERMINAL_SIGNALS: [i32; 4] = [libc::SIGHUP, libc::SIGINT, libc::SIGTERM, libc::SIGTSTP];
struct TerminalMode {
    fd: i32,
    original: libc::termios,
    resume: Option<libc::termios>,
    bracketed: bool,
}

impl TerminalMode {
    fn paste(&self, enabled: bool) {
        if self.bracketed {
            let marker = if enabled {
                b"\x1b[?2004h"
            } else {
                b"\x1b[?2004l"
            };
            unsafe {
                libc::write(2, marker.as_ptr().cast(), marker.len());
            }
        }
    }
}

thread_local! {
    static TERMINAL_WATCH: Cell<bool> = const { Cell::new(false) };
    static TERMINAL_MODES: std::cell::RefCell<Vec<TerminalMode>> = const { std::cell::RefCell::new(Vec::new()) };
}
static TERMINAL_STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn defer_terminal(sig: i32) {
    if sig == libc::SIGTSTP {
        TERMINAL_STOP.store(true, Relaxed);
    } else {
        terminate(sig);
    }
}

pub(crate) struct TerminalSignals {
    outermost: bool,
}

impl TerminalSignals {
    pub(crate) fn new(fd: i32, original: libc::termios, bracketed: bool) -> io::Result<Self> {
        TERMINAL_MODES.with_borrow_mut(|modes| {
            modes.push(TerminalMode {
                fd,
                original,
                resume: None,
                bracketed,
            })
        });
        let guard = Self {
            outermost: !TERMINAL_WATCH.replace(true),
        };
        if guard.outermost {
            for sig in TERMINAL_SIGNALS {
                if disposition(sig)?.sa_sigaction == libc::SIG_DFL {
                    set_disposition(sig, &action(defer_terminal as *const () as usize))?;
                }
            }
        }
        Ok(guard)
    }

    // Configuration performed by a completion callback can outlive its editor.
    // Record the shell's underlying disposition in the trap table.
    fn original(sig: i32) -> io::Result<libc::sigaction> {
        let old = disposition(sig)?;
        if old.sa_sigaction == defer_terminal as *const () as usize
            || sig == libc::SIGINT && old.sa_sigaction == foreground_interrupt as *const () as usize
        {
            Ok(action(libc::SIG_DFL))
        } else {
            Ok(old)
        }
    }

    fn apply_trap(sig: i32, new: &libc::sigaction) -> io::Result<()> {
        if new.sa_sigaction == libc::SIG_DFL
            && TERMINAL_WATCH.get()
            && TERMINAL_SIGNALS.contains(&sig)
        {
            set_disposition(sig, &action(defer_terminal as *const () as usize))
        } else {
            set_disposition(sig, new)
        }
    }

    // A completion or trap can be running a nested reader. Put every tty
    // back into its caller's mode before stopping, then reinstate the exact
    // modes each one had (including a completion callback's temporary VMIN).
    fn stop_pending() {
        if !TERMINAL_STOP.load(Relaxed) || !TERMINAL_STOP.swap(false, Relaxed) {
            return;
        }
        let sig = libc::SIGTSTP;
        let Ok(previous) = disposition(sig) else {
            return;
        };
        TERMINAL_MODES.with_borrow_mut(|modes| {
            for mode in modes.iter_mut().rev() {
                let mut current = mode.original;
                if unsafe { crate::sys::tcgetattr(mode.fd, &mut current) } == 0 {
                    mode.paste(false);
                    unsafe { crate::sys::tcsetattr(mode.fd, libc::TCSANOW, &mode.original) };
                    mode.resume = Some(current);
                }
            }
            // A wait may currently be holding a blocked signal mask.
            let mut set = unsafe { std::mem::zeroed() };
            unsafe {
                crate::sys::sigemptyset(&mut set);
                crate::sys::sigaddset(&mut set, sig);
            }
            let mut old = unsafe { std::mem::zeroed() };
            if set_disposition(sig, &action(libc::SIG_DFL)).is_ok() {
                if unsafe { crate::sys::sigprocmask(libc::SIG_UNBLOCK, &set, &mut old) } == 0 {
                    unsafe {
                        crate::sys::raise(sig);
                        crate::sys::sigprocmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
                    }
                }
                let _ = set_disposition(sig, &previous);
            }
            for mode in modes.iter_mut() {
                if let Some(current) = mode.resume.take() {
                    unsafe { crate::sys::tcsetattr(mode.fd, libc::TCSANOW, &current) };
                    mode.paste(true);
                }
            }
        });
    }

    fn reset(redeliver: bool) {
        for sig in TERMINAL_SIGNALS {
            if !disposition(sig)
                .is_ok_and(|d| d.sa_sigaction == defer_terminal as *const () as usize)
            {
                continue;
            }
            let _ = set_disposition(sig, &action(libc::SIG_DFL));
            if redeliver && TERMINATING.load(Relaxed) == sig {
                unsafe { crate::sys::raise(sig) };
            }
        }
    }
}

impl Drop for TerminalSignals {
    fn drop(&mut self) {
        TERMINAL_MODES.with_borrow_mut(|modes| modes.pop());
        if self.outermost {
            Self::stop_pending();
            TERMINAL_WATCH.set(false);
            Self::reset(true);
        }
    }
}

// A noninteractive Bash-mode shell shares its foreground child's process group.
// Ctrl-C ends the script only when the child was itself terminated by SIGINT.
static WAIT_INT: AtomicBool = AtomicBool::new(false);
static CHILD_INT: AtomicBool = AtomicBool::new(false);
extern "C" fn foreground_interrupt(_: i32) {
    WAIT_INT.store(true, Relaxed);
}
extern "C" fn shell_quit(_: i32) {}

pub(crate) fn shell_quit_mode(posix: bool) {
    let Ok(old) = disposition(libc::SIGQUIT) else {
        return;
    };
    let handler = shell_quit as *const () as usize;
    if !posix && old.sa_sigaction == libc::SIG_DFL {
        let _ = set_disposition(libc::SIGQUIT, &action(handler));
    } else if posix && old.sa_sigaction == handler {
        let _ = set_disposition(libc::SIGQUIT, &action(libc::SIG_DFL));
    }
}

pub(crate) struct ForegroundInterrupt(Option<libc::sigaction>);
static FOREGROUND_GUARD: AtomicBool = AtomicBool::new(false);
impl ForegroundInterrupt {
    pub(crate) fn new(session: &Session, foreground: bool) -> Self {
        if !foreground || session.interactive || session.posix || session.jobs.controlling() {
            return Self(None);
        }
        let Ok(old) = disposition(libc::SIGINT) else {
            return Self(None);
        };
        if old.sa_sigaction != libc::SIG_DFL && old.sa_sigaction != terminate as *const () as usize
        {
            return Self(None);
        }
        WAIT_INT.store(false, Relaxed);
        CHILD_INT.store(false, Relaxed);
        Self(
            set_disposition(
                libc::SIGINT,
                &action(foreground_interrupt as *const () as usize),
            )
            .ok()
            .map(|()| {
                FOREGROUND_GUARD.store(true, Relaxed);
                old
            }),
        )
    }
    pub(crate) fn child_signaled(signal: i32) {
        if signal == libc::SIGINT {
            CHILD_INT.store(true, Relaxed);
        }
    }
}
impl Drop for ForegroundInterrupt {
    fn drop(&mut self) {
        if let Some(old) = &self.0 {
            if FOREGROUND_GUARD.swap(false, Relaxed) {
                let _ = set_disposition(libc::SIGINT, old);
                if WAIT_INT.swap(false, Relaxed) && CHILD_INT.swap(false, Relaxed) {
                    unsafe {
                        crate::sys::raise(libc::SIGINT);
                    }
                }
            } else {
                WAIT_INT.store(false, Relaxed);
                CHILD_INT.store(false, Relaxed);
            }
        }
    }
}

// The highest user signal on Linux is 64. EXIT is synthetic and never
// enters these masks, leaving exactly one bit for each real signal.
const fn signal_bit(sig: i32) -> u64 {
    1u64 << (sig - 1)
}

static PENDING: AtomicU64 = AtomicU64::new(0);

extern "C" fn record(sig: i32) {
    if sig == libc::SIGCHLD {
        job_changed();
    }
    PENDING.fetch_or(signal_bit(sig), Relaxed);
}

// A single kernel SIGCHLD can cover several waitable children. Count the
// statuses consumed by the interpreter, including when wait blocks on a
// different PID. A bare signal wakes the interpreter to check for statuses.
static CHILD_GENERATION: AtomicUsize = AtomicUsize::new(1);

// A sibling may consume input between a readiness check and the script read.
// Let SIGCHLD interrupt that read. Restore syscall restart before executing
// any script, callback or other code that shares the signal disposition.
#[derive(Default)]
pub(crate) struct StreamChildWake {
    previous: Option<libc::sigaction>,
    mask: Option<wait_mask::SignalMask>,
    watched: bool,
}

impl StreamChildWake {
    pub(crate) fn new(traps: &mut Traps) -> Self {
        let ordinary = traps.child_generation().is_some();
        let mut guard = Self::default();
        let Ok(old) = disposition(libc::SIGCHLD) else {
            return guard;
        };
        let mut handler = old;
        if old.sa_sigaction == libc::SIG_DFL {
            handler = action(note_child as *const () as usize);
        } else if old.sa_sigaction != note_child as *const () as usize
            && old.sa_sigaction != record as *const () as usize
        {
            return guard;
        }
        if old.sa_flags & libc::SA_RESTART != 0 || old.sa_sigaction != handler.sa_sigaction {
            handler.sa_flags &= !libc::SA_RESTART;
            if set_disposition(libc::SIGCHLD, &handler).is_err() {
                return guard;
            }
            guard.previous = Some(old);
        }
        if !ordinary {
            // As in an explicit wait, permit CHLD only inside this I/O
            // operation. Restore the caller's mask before any shell code runs.
            let mut child = unsafe { std::mem::zeroed() };
            let mut previous = unsafe { std::mem::zeroed() };
            unsafe {
                crate::sys::sigemptyset(&mut child);
                crate::sys::sigaddset(&mut child, libc::SIGCHLD);
                if crate::sys::sigprocmask(libc::SIG_UNBLOCK, &child, &mut previous) != 0 {
                    return guard;
                }
            }
            guard.mask = Some(wait_mask::SignalMask(previous));
        }
        guard.watched = true;
        guard
    }

    // FIFO open has no pselect equivalent. A child can exit between the
    // last poll and open(2), or its signal can reach a different thread.
    // Relay an observed transition until the opening thread leaves the syscall.
    // Join before running any shell code or changing a signal disposition.
    pub(crate) fn blocking_open<T>(&self, before: usize, open: impl FnOnce() -> T) -> T {
        let thread = unsafe { libc::pthread_self() } as usize;
        let done = crate::thread_completion::Completion::default();
        std::thread::scope(|scope| {
            let opened = done.on_drop();
            let relay = std::thread::Builder::new().spawn_scoped(scope, || {
                while !done.wait(1, std::time::Duration::from_millis(40)) {
                    if CHILD_GENERATION.load(Relaxed) != before {
                        unsafe {
                            libc::pthread_kill(thread as libc::pthread_t, libc::SIGCHLD);
                        }
                    }
                }
            });
            let result = open();
            drop(opened);
            if let Ok(relay) = relay {
                let _ = relay.join();
            }
            result
        })
    }

    pub(crate) fn generation(&self) -> Option<usize> {
        self.watched.then(|| CHILD_GENERATION.load(Relaxed))
    }
}

impl Drop for StreamChildWake {
    fn drop(&mut self) {
        drop(self.mask.take());
        if let Some(old) = &self.previous {
            let _ = set_disposition(libc::SIGCHLD, old);
        }
    }
}

impl Session {
    pub(crate) fn has_pending_children(&self) -> bool {
        self.substitutions.has_pending() || self.jobs.has_children()
    }

    pub(crate) fn wait_for_input(
        &mut self,
        fd: i32,
        timeout: Option<std::time::Duration>,
        watch_traps: bool,
    ) -> io::Result<bool> {
        let has_children = self.has_pending_children();
        let generation = if has_children {
            // Snapshot before collecting statuses. pselect rechecks this value
            // under the signal mask so a child cannot exit in the sleep window.
            let generation = self.traps.child_generation();
            self.jobs.poll_changes(&mut self.traps);
            self.substitutions.reap(&mut self.traps);
            generation
        } else {
            None
        };
        // A child watch alone must not turn the caller's nonblocking
        // descriptor into a blocking one. A read deadline requests a wait.
        if timeout.is_none() && !watch_traps {
            if !self.has_pending_children() {
                return Ok(true);
            }
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
            if flags >= 0 && flags & libc::O_NONBLOCK != 0 {
                return Ok(true);
            }
        }
        // An inherited blocked SIGCHLD cannot wake pselect. Recheck only
        // while a child is outstanding, preserving the calling signal mask.
        let quantum = std::time::Duration::from_millis(50);
        let retry = has_children && generation.is_none() && timeout.is_none_or(|t| t > quantum);
        let ready = wait_mask::wait_readable_after(
            fd,
            if retry { Some(quantum) } else { timeout },
            watch_traps.then_some(&self.traps),
            generation,
        )?;
        if !ready && retry {
            Err(io::ErrorKind::Interrupted.into())
        } else {
            Ok(ready)
        }
    }
}

pub(crate) fn job_changed() {
    CHILD_GENERATION.fetch_add(1, Relaxed);
}

extern "C" fn note_child(_: i32) {
    job_changed();
}

const CHILD_TRAP_OFF: u8 = 0;
const CHILD_TRAP_ARMED: u8 = 1;
const CHILD_TRAP_RUNNING: u8 = 2;
static CHILD_TRAP: AtomicU8 = AtomicU8::new(CHILD_TRAP_OFF);
static CHILD_EVENTS: AtomicUsize = AtomicUsize::new(0);
thread_local! {
    // Only the interpreter touches this set, never the signal handler.
    static ACTION_CHILDREN: std::cell::RefCell<foldhash::HashSet<libc::pid_t>> = Default::default();
}

pub(crate) fn note_action_children(pids: impl Iterator<Item = libc::pid_t>) {
    if CHILD_TRAP.load(Relaxed) == CHILD_TRAP_RUNNING {
        ACTION_CHILDREN.with_borrow_mut(|children| children.extend(pids));
    }
}

pub(crate) fn waitpid(pid: libc::pid_t, status: &mut i32, flags: i32) -> libc::pid_t {
    ChildWatch::Direct.waitpid(pid, status, flags)
}

#[derive(Clone, Copy)]
pub(crate) enum ChildWatch {
    Direct,
    Background,
    ExceptJob(u32),
    ExceptPid(libc::pid_t),
    // A bare wait selects all active jobs and at most the last substitution.
    BareWait(Option<libc::pid_t>),
}

impl ChildWatch {
    pub(crate) fn waitpid(self, pid: libc::pid_t, status: &mut i32, flags: i32) -> libc::pid_t {
        let got = unsafe { libc::waitpid(pid, status, flags) };
        if got > 0 {
            let notify = match CHILD_TRAP.load(Relaxed) {
                CHILD_TRAP_ARMED => true,
                CHILD_TRAP_RUNNING => ACTION_CHILDREN.with_borrow_mut(|children| {
                    let owned = if libc::WIFEXITED(*status) || libc::WIFSIGNALED(*status) {
                        children.remove(&got)
                    } else {
                        children.contains(&got)
                    };
                    let passive = match self {
                        Self::Direct => false,
                        Self::ExceptPid(target) => got != target,
                        Self::BareWait(last) => Some(got) != last,
                        Self::Background | Self::ExceptJob(_) => true,
                    };
                    passive && !owned
                }),
                _ => false,
            };
            if notify && CHILD_EVENTS.fetch_add(1, Relaxed) == 0 {
                record(libc::SIGCHLD);
            }
        }
        got
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ChildEvent {
    Exited(u8),
    Signaled(i32),
    Stopped(i32),
    Continued,
}

impl ChildEvent {
    // The input is the status word from a successful waitpid.
    pub(crate) fn decode(status: i32) -> Self {
        if libc::WIFEXITED(status) {
            Self::Exited(libc::WEXITSTATUS(status) as u8)
        } else if libc::WIFSTOPPED(status) {
            Self::Stopped(libc::WSTOPSIG(status))
        } else if libc::WIFCONTINUED(status) {
            Self::Continued
        } else {
            Self::Signaled(libc::WTERMSIG(status))
        }
    }

    pub(crate) fn exit_status(self) -> Option<u8> {
        match self {
            Self::Exited(code) => Some(code),
            Self::Signaled(signal) => Some(signal_status(signal)),
            Self::Stopped(_) | Self::Continued => None,
        }
    }
}

// One waitid(2) tells whether any child has a reportable state change. With
// none pending, a per-child waitpid scan of the job table would find nothing.
// Errors, including ECHILD for children reaped elsewhere, keep the full scan.
pub(crate) fn pending_child() -> io::Result<Option<libc::pid_t>> {
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let flags = libc::WEXITED | libc::WSTOPPED | libc::WCONTINUED | libc::WNOHANG | libc::WNOWAIT;
    loop {
        if unsafe { libc::waitid(libc::P_ALL, 0, &mut info, flags) } == 0 {
            let pid = unsafe { info.si_pid() };
            return Ok((pid != 0).then_some(pid));
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// Wait for a child. None means that a signal is ending the shell.
pub(crate) fn child_event_unless_ending(pid: libc::pid_t) -> io::Result<Option<ChildEvent>> {
    let mut status = 0;
    while ending_signal().is_none() {
        if waitpid(pid, &mut status, 0) >= 0 {
            return Ok(Some(ChildEvent::decode(status)));
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
    Ok(None)
}

/// Retry interrupted waits while accounting for trapped SIGCHLD.
pub(crate) fn child_event(pid: libc::pid_t, flags: i32) -> io::Result<Option<ChildEvent>> {
    ChildWatch::Direct.event(pid, flags)
}

impl ChildWatch {
    pub(crate) fn event(self, pid: libc::pid_t, flags: i32) -> io::Result<Option<ChildEvent>> {
        let mut status = 0;
        loop {
            match self.waitpid(pid, &mut status, flags) {
                0 => return Ok(None),
                -1 => {
                    let err = io::Error::last_os_error();
                    if err.kind() != io::ErrorKind::Interrupted {
                        return Err(err);
                    }
                }
                _ => return Ok(Some(ChildEvent::decode(status))),
            }
        }
    }
}

// Pseudo-traps never enter the OS signal API or the pending signal bitset.
const DEBUG: i32 = i32::MAX - 2;
const ERR: i32 = i32::MAX - 1;
const RETURN: i32 = i32::MAX;
pub(crate) const PSEUDO_SIGNALS: [&str; 3] = ["DEBUG", "ERR", "RETURN"];
pub(crate) fn listed_number(name: &str, posix: bool) -> Option<i32> {
    if posix && name.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("SIG")) {
        return None;
    }
    let signal = trap_number(name)?;
    Some(exposed_number(signal))
}
fn exposed_number(sig: i32) -> i32 {
    #[cfg(target_os = "macos")]
    const NSIG: i32 = 32;
    #[cfg(target_os = "linux")]
    const NSIG: i32 = 65;
    match sig {
        DEBUG => NSIG,
        ERR => NSIG + 1,
        RETURN => NSIG + 2,
        other => other,
    }
}
fn trap_number(name: &str) -> Option<i32> {
    if name.eq_ignore_ascii_case("DEBUG") {
        Some(DEBUG)
    } else if name.eq_ignore_ascii_case("ERR") {
        Some(ERR)
    } else if name.eq_ignore_ascii_case("RETURN") {
        Some(RETURN)
    } else {
        number(name)
    }
}

#[derive(Clone)]
pub(crate) struct Entry {
    command: std::rc::Rc<str>,
    original: Option<libc::sigaction>,
}

fn share_command(command: &str) -> std::rc::Rc<str> {
    if command.is_empty() {
        thread_local! {
            static EMPTY: std::rc::Rc<str> = std::rc::Rc::from("");
        }
        return EMPTY.with(std::rc::Rc::clone);
    }
    command.into()
}

// Only installed actions occupy storage. Signals and the three pseudo-traps
// form a small, bounded key space; keep them in signal order for listing.
#[derive(Default, Clone)]
struct Actions {
    ordered: Vec<(i32, Entry)>,
}

impl Actions {
    fn position(&self, sig: i32) -> Result<usize, usize> {
        self.ordered.binary_search_by_key(&sig, |&(key, _)| key)
    }

    fn get(&self, sig: i32) -> Option<&Entry> {
        self.ordered
            .iter()
            .find(|(key, _)| *key == sig)
            .map(|(_, action)| action)
    }

    fn insert(&mut self, sig: i32, entry: Entry) {
        match self.position(sig) {
            Ok(index) => self.ordered[index].1 = entry,
            Err(index) => self.ordered.insert(index, (sig, entry)),
        }
    }

    fn remove(&mut self, sig: i32) -> Option<Entry> {
        Some(self.ordered.remove(self.position(sig).ok()?).1)
    }
}

#[derive(Default, Clone)]
pub struct Traps {
    entries: Actions,
    pub(crate) parsed_actions: crate::input::TrapPrograms,
    inherited_listing: Option<std::rc::Rc<Actions>>,
    notification_watch: Option<bool>,
    notification_generation: usize,
    command_observer: bool,
    running: u64,
    handling_debug: bool,
    handling_error: bool,
    handling_return: bool,
    handling_exit: bool,
    interactive_hup: bool,
    interactive_handlers: bool,
    interactive_origin: bool,
    pub before_return: u8,
    current_action: Option<ActionStatus>,
    async_resettable: u64,
    queried_dispositions: Cell<u64>,
    ignored_dispositions: Cell<u64>,
    implicit: Vec<(i32, libc::sigaction)>,
}

#[derive(Clone, Copy)]
struct ActionStatus {
    signal: i32,
    scope_depth: u32,
    status: u8,
}

fn action(handler: usize) -> libc::sigaction {
    let mut a: libc::sigaction = unsafe { std::mem::zeroed() };
    a.sa_sigaction = handler;
    unsafe { crate::sys::sigemptyset(&mut a.sa_mask) };
    a
}

pub(crate) fn terminating_pipe() -> bool {
    TERMINATING.load(Relaxed) == libc::SIGPIPE
}
pub(crate) fn terminating_signal() -> Option<i32> {
    let signal = TERMINATING.load(Relaxed);
    (signal != 0).then_some(signal)
}

// A signal that ends the shell without waiting for a child, unlike SIGINT.
pub(crate) fn ending_signal() -> Option<i32> {
    terminating_signal().filter(|&sig| !matches!(sig, libc::SIGINT | libc::SIGPIPE))
}

pub(crate) fn disposition(sig: i32) -> io::Result<libc::sigaction> {
    // libc may write only the kernel-sized prefix of a signal mask. Start
    // with initialized storage because traps save and restore the whole action.
    let mut old: libc::sigaction = unsafe { std::mem::zeroed() };
    if unsafe { libc::sigaction(sig, std::ptr::null(), &mut old) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(old)
}

fn set_disposition(sig: i32, new: &libc::sigaction) -> io::Result<()> {
    if sig == libc::SIGINT {
        FOREGROUND_GUARD.store(false, Relaxed);
    }
    if unsafe { libc::sigaction(sig, new, std::ptr::null_mut()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub(crate) fn stop_for_terminal() -> io::Result<()> {
    let previous = disposition(libc::SIGTTIN)?;
    set_disposition(libc::SIGTTIN, &action(libc::SIG_DFL))?;
    // Only this shell needs to wait for its controlling shell's handoff.
    let result = unsafe { crate::sys::raise(libc::SIGTTIN) };
    let result = if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    };
    set_disposition(libc::SIGTTIN, &previous)?;
    result
}

pub(crate) fn listen_for_interrupts() -> io::Result<()> {
    // Interrupt terminal reads. Foreground executables receive the default
    // disposition on exec, unless the shell originally inherited SIG_IGN.
    let handler = action(crate::interrupt as *const () as usize);
    for sig in [libc::SIGINT, libc::SIGQUIT, libc::SIGTERM] {
        if disposition(sig)?.sa_sigaction != libc::SIG_IGN {
            set_disposition(sig, &handler)?;
        }
    }
    Ok(())
}

// Stable Rust overrides SIGPIPE before main. Save the disposition inherited at
// exec for developer builds. Distribution builds ask rustc to inherit it.
#[cfg(not(tonari_inherit_sigpipe))]
mod entry_pipe {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    static IGNORED: AtomicBool = AtomicBool::new(false);

    #[used]
    #[cfg_attr(target_os = "linux", unsafe(link_section = ".init_array"))]
    #[cfg_attr(target_os = "macos", unsafe(link_section = "__DATA,__mod_init_func"))]
    static SAVE: extern "C" fn() = {
        extern "C" fn save() {
            if let Ok(old) = super::disposition(libc::SIGPIPE) {
                IGNORED.store(old.sa_sigaction == libc::SIG_IGN, Relaxed);
            }
        }
        save
    };

    pub(super) fn restore() {
        if !IGNORED.load(Relaxed) {
            unsafe {
                libc::signal(libc::SIGPIPE, libc::SIG_DFL);
            }
        }
    }
}

static INHERITED_CHLD_IGNORED: AtomicBool = AtomicBool::new(false);

pub fn enter_process() {
    #[cfg(not(tonari_inherit_sigpipe))]
    entry_pipe::restore();
    // std installs its stack-overflow handlers only over SIG_DFL. An explicit
    // kill delivers just one signal, so returning from that handler loses it.
    reset_caught_signals(&[libc::SIGBUS, libc::SIGSEGV]);
    adopt_child_disposition();
}

pub(crate) fn adopt_child_disposition() {
    // An inherited SIG_IGN automatically discards child exit status on Linux.
    if disposition(libc::SIGCHLD).is_ok_and(|d| d.sa_sigaction == libc::SIG_IGN) {
        INHERITED_CHLD_IGNORED.store(true, Relaxed);
        unsafe {
            libc::signal(libc::SIGCHLD, libc::SIG_DFL);
        }
    }
}

pub(crate) fn reset_caught_signals(signals: &[i32]) {
    for &sig in signals {
        if disposition(sig)
            .is_ok_and(|old| !matches!(old.sa_sigaction, libc::SIG_DFL | libc::SIG_IGN))
        {
            unsafe {
                libc::signal(sig, libc::SIG_DFL);
            }
        }
    }
}

impl Traps {
    pub(crate) fn in_nested_action(&self) -> bool {
        self.handling_debug || self.handling_error || self.handling_return
    }

    pub fn in_action_child(&self, scope_depth: u32) -> bool {
        self.current_action
            .is_some_and(|action| scope_depth > action.scope_depth)
    }

    pub(crate) fn in_exit_action(&self) -> bool {
        self.handling_exit
    }

    pub fn in_action(&self) -> bool {
        self.current_action.is_some()
    }

    pub fn implicit_status(&self, scope_depth: u32, exiting: bool) -> Option<u8> {
        let action = self.current_action?;
        (action.signal != DEBUG
            && (scope_depth == action.scope_depth || exiting && action.signal == 0))
            .then_some(action.status)
    }

    pub(crate) fn read_handler(&self) -> bool {
        self.entries
            .ordered
            .iter()
            .any(|(sig, entry)| wait_mask::is_os_signal(*sig) && !entry.command.is_empty())
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn fifo_interrupt(&self) -> Option<i32> {
        if let Some(sig) = terminating_signal() {
            return Some(sig);
        }
        if TERMINAL_STOP.load(Relaxed) {
            return Some(libc::SIGTSTP);
        }
        if crate::INTERRUPTED.load(Relaxed) {
            return Some(libc::SIGINT);
        }
        let pending = PENDING.load(Relaxed) & !self.running & !signal_bit(libc::SIGCHLD);
        (pending != 0).then(|| 1 + pending.trailing_zeros() as i32)
    }

    pub(crate) fn terminal_pending(&self) -> bool {
        self.read_pending() || TERMINAL_STOP.load(Relaxed)
    }

    pub(crate) fn read_pending(&self) -> bool {
        TERMINATING.load(Relaxed) != 0 || PENDING.load(Relaxed) & !self.running != 0
    }

    pub(crate) fn watches_termination(&self) -> bool {
        !self.implicit.is_empty() || self.interactive_hup || TERMINAL_WATCH.get()
    }
    pub fn has_explicit_traps(&self) -> bool {
        !self.entries.ordered.is_empty()
    }

    // An ignored signal and an EXIT action cannot observe the middle of an
    // inert builtin. Termination and pending actions are dispatched at command
    // boundaries. Keep real children when SIGCHLD or tracing is observable.
    pub(crate) fn observes_commands(&self) -> bool {
        self.in_action() || self.command_observer
    }

    fn refresh_command_observer(&mut self) {
        self.command_observer = self
            .entries
            .ordered
            .iter()
            .any(|(sig, action)| *sig != 0 && !action.command.is_empty());
    }

    pub(crate) fn can_replace_shell(&self) -> bool {
        !self.interactive_hup
            && !self.in_action()
            && self
                .entries
                .ordered
                .iter()
                .all(|(_, entry)| entry.command.is_empty())
    }

    pub fn active(&self) -> bool {
        self.has_explicit_traps() || self.interactive_hup || TERMINAL_WATCH.get()
    }

    pub fn init_hangup(&mut self) -> io::Result<()> {
        self.queried_dispositions.set(0);
        self.interactive_origin = true;
        self.interactive_handlers = true;
        if disposition(libc::SIGHUP)?.sa_sigaction == libc::SIG_DFL {
            set_disposition(libc::SIGHUP, &action(terminate as *const () as usize))?;
            self.interactive_hup = true;
        }
        Ok(())
    }

    pub fn ignore_async(&mut self, sig: i32) {
        self.queried_dispositions.set(0);
        let old = unsafe { libc::signal(sig, libc::SIG_IGN) };
        if old != libc::SIG_IGN && old != libc::SIG_ERR {
            self.async_resettable |= signal_bit(sig);
        }
    }

    pub fn ignores(&self, signal: i32) -> bool {
        self.entries
            .get(signal)
            .is_some_and(|e| e.command.is_empty())
    }

    pub(crate) fn child_generation(&mut self) -> Option<usize> {
        let watched = *self.notification_watch.get_or_insert_with(|| {
            // Leave explicit handlers and blocked or inherited ignores alone.
            let mut mask = unsafe { std::mem::zeroed() };
            if unsafe { crate::sys::sigprocmask(libc::SIG_BLOCK, std::ptr::null(), &mut mask) } != 0
                || unsafe { crate::sys::sigismember(&mask, libc::SIGCHLD) } != 0
            {
                return false;
            }
            let Ok(old) = disposition(libc::SIGCHLD) else {
                return false;
            };
            if old.sa_sigaction == note_child as *const () as usize
                || old.sa_sigaction == record as *const () as usize
            {
                return true;
            }
            if old.sa_sigaction != libc::SIG_DFL {
                return false;
            }
            let mut handler = action(note_child as *const () as usize);
            handler.sa_flags = libc::SA_RESTART;
            let installed = set_disposition(libc::SIGCHLD, &handler).is_ok();
            job_changed(); // Reap a child that finished before installation.
            installed
        });
        watched.then(|| CHILD_GENERATION.load(Relaxed))
    }

    pub(crate) fn notification_pending(&mut self) -> bool {
        let Some(generation) = self.child_generation() else {
            return true;
        };
        generation != std::mem::replace(&mut self.notification_generation, generation)
    }

    pub(crate) fn child_ignores_chld(&self) -> bool {
        self.ignores(libc::SIGCHLD)
            || INHERITED_CHLD_IGNORED.load(Relaxed) && !self.catches(libc::SIGCHLD)
    }

    pub(crate) fn export_child_dispositions(&self) {
        if self.child_ignores_chld() {
            // Only change the forked external process. SIG_IGN in its parent
            // would let the kernel discard statuses from other live children.
            unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
        }
    }

    pub(crate) fn in_child_trap(&self) -> bool {
        self.running & signal_bit(libc::SIGCHLD) != 0
    }

    pub(crate) fn owns_action(&self, sig: i32, source: &std::rc::Rc<str>) -> bool {
        self.entries
            .get(sig)
            .is_some_and(|entry| std::rc::Rc::ptr_eq(&entry.command, source))
    }

    pub fn catches(&self, signal: i32) -> bool {
        self.entries
            .get(signal)
            .is_some_and(|e| !e.command.is_empty())
    }

    pub(crate) fn exit_command(&self) -> Option<&std::rc::Rc<str>> {
        self.entries.get(0).map(|entry| &entry.command)
    }

    pub(crate) fn discard_inherited_exit(&mut self, inherited: Option<&std::rc::Rc<str>>) {
        if let Some(old) = inherited
            && self
                .exit_command()
                .is_some_and(|current| std::rc::Rc::ptr_eq(old, current))
        {
            self.discard_exit();
        }
    }

    // Bash runs EXIT cleanup on asynchronous termination before restoring the
    // default action and delivering the original signal to itself.
    pub(crate) fn discard_exit(&mut self) {
        if self.entries.remove(0).is_some() {
            let _ = self.watch_exit(false);
        }
    }
    fn watch_exit(&mut self, enable: bool) -> io::Result<()> {
        if !enable {
            for (sig, old) in std::mem::take(&mut self.implicit) {
                if self.entries.get(sig).is_none() {
                    let _ = TerminalSignals::apply_trap(sig, &old);
                }
            }
        } else if self.implicit.is_empty() {
            for sig in [
                libc::SIGHUP,
                libc::SIGINT,
                libc::SIGTERM,
                libc::SIGUSR1,
                libc::SIGUSR2,
                libc::SIGALRM,
                libc::SIGVTALRM,
                libc::SIGXCPU,
                libc::SIGXFSZ,
                libc::SIGPIPE,
            ] {
                let entry = self.entries.get(sig);
                let old = match entry {
                    Some(entry) => entry.original.unwrap(),
                    None => TerminalSignals::original(sig)?,
                };
                if old.sa_sigaction != libc::SIG_DFL {
                    continue;
                }
                if entry.is_none() {
                    set_disposition(sig, &action(terminate as *const () as usize))?;
                }
                self.implicit.push((sig, old));
            }
        }
        Ok(())
    }

    fn implicit_action(&self, sig: i32) -> Option<&libc::sigaction> {
        self.implicit
            .iter()
            .find(|(n, _)| *n == sig)
            .map(|(_, old)| old)
    }

    fn set(&mut self, sig: i32, command: &str, interactive: bool, posix: bool) -> io::Result<()> {
        self.queried_dispositions.set(0);
        self.inherited_listing = None;
        if sig == 0 {
            self.watch_exit(command != "-" && !command.is_empty())?;
        }
        let real = is_os_signal(sig) && sig != libc::SIGSTOP && sig != libc::SIGKILL;
        let mut original;
        if let Some(old) = self.entries.get(sig) {
            original = old.original.unwrap_or_else(|| action(libc::SIG_DFL));
        } else if let Some(old) = self.implicit_action(sig) {
            original = *old;
        } else if real {
            original = TerminalSignals::original(sig)?;
            if original.sa_sigaction == libc::SIG_IGN
                || sig == libc::SIGCHLD && INHERITED_CHLD_IGNORED.load(Relaxed)
            {
                if !interactive
                    && !self.interactive_origin
                    && self.async_resettable & (signal_bit(sig)) == 0
                {
                    return Ok(());
                }
                original = if self.interactive_handlers
                    && matches!(sig, libc::SIGINT | libc::SIGQUIT | libc::SIGTERM)
                {
                    action(crate::interrupt as *const () as usize)
                } else {
                    action(libc::SIG_DFL)
                };
            }
        } else {
            original = action(libc::SIG_DFL);
        }
        if real {
            let new = match command {
                "-" if self.implicit_action(sig).is_some()
                    || sig == libc::SIGHUP && self.interactive_hup =>
                {
                    action(terminate as *const () as usize)
                }
                // The shell catches QUIT in Bash mode. exec resets a caught
                // handler, whereas SIG_IGN would leak into the new program.
                "-" if !posix
                    && sig == libc::SIGQUIT
                    && self.async_resettable & signal_bit(sig) != 0 =>
                {
                    action(shell_quit as *const () as usize)
                }
                "-" => original,
                "" if sig == libc::SIGCHLD => action(libc::SIG_DFL), // keep children waitable
                "" => action(libc::SIG_IGN),
                _ => action(record as *const () as usize),
            };
            TerminalSignals::apply_trap(sig, &new)?;
        }
        if sig == libc::SIGCHLD {
            self.notification_watch = None;
            job_changed();
            let watch = command != "-" && !command.is_empty();
            if !watch {
                CHILD_EVENTS.store(0, Relaxed);
            }
            // Explicit reinstallation opts subsequent child events into the next batch.
            CHILD_TRAP.store(u8::from(watch), Relaxed);
        }
        self.parsed_actions.forget(sig);
        if command == "-" {
            self.entries.remove(sig);
        } else {
            self.entries.insert(
                sig,
                Entry {
                    command: share_command(command),
                    original: real.then_some(original),
                },
            );
        }
        self.refresh_command_observer();
        Ok(())
    }

    fn hide(&mut self, sig: i32, inherit: bool) -> Option<Entry> {
        if inherit {
            None
        } else {
            let entry = self.entries.remove(sig);
            if entry.is_some() {
                self.refresh_command_observer();
            }
            entry
        }
    }

    fn restore(&mut self, sig: i32, hidden: Option<Entry>) {
        if let Some(saved) = hidden {
            if self.entries.get(sig).is_none() {
                self.entries.insert(sig, saved);
            }
            self.refresh_command_observer();
        }
    }

    pub fn enter_source(&mut self, traced: bool) -> Option<Entry> {
        self.hide(DEBUG, traced)
    }
    pub fn leave_source(&mut self, saved: Option<Entry>) {
        self.restore(DEBUG, saved);
    }
    pub fn return_handler(&self) -> bool {
        !self.handling_return && !self.handling_debug && self.catches(RETURN)
    }

    pub fn debug_handler(&self) -> bool {
        !self.handling_debug && self.catches(DEBUG)
    }

    pub fn enter_function(
        &mut self,
        errtrace: bool,
        functrace: bool,
    ) -> (Option<Entry>, Option<Entry>, Option<Entry>) {
        if self.entries.ordered.is_empty() {
            return (None, None, None);
        }
        (
            self.hide(ERR, errtrace),
            self.hide(RETURN, functrace),
            self.hide(DEBUG, functrace),
        )
    }

    pub fn leave_function(&mut self, hidden: (Option<Entry>, Option<Entry>, Option<Entry>)) {
        self.restore(ERR, hidden.0);
        self.restore(RETURN, hidden.1);
        self.restore(DEBUG, hidden.2);
    }

    pub fn error_handler(&self) -> bool {
        self.catches(ERR) && !self.handling_error
    }

    pub fn after_fork(&mut self, errtrace: bool, functrace: bool) {
        if TERMINAL_WATCH.replace(false) {
            TERMINAL_MODES.with_borrow_mut(Vec::clear);
            TERMINAL_STOP.store(false, Relaxed);
            TerminalSignals::reset(false);
        }
        if FOREGROUND_GUARD.swap(false, Relaxed)
            && disposition(libc::SIGINT)
                .is_ok_and(|a| a.sa_sigaction == foreground_interrupt as *const () as usize)
        {
            let _ = set_disposition(libc::SIGINT, &action(libc::SIG_DFL));
        }
        self.queried_dispositions.set(0);
        self.handling_exit = false;
        self.parsed_actions = Default::default();
        self.notification_watch = None;
        self.current_action = None;
        // A still-running inherited handler must not re-enter itself.
        self.handling_debug &= functrace;
        self.handling_return &= functrace;
        self.handling_error &= errtrace;
        self.running = 0;
        PENDING.store(0, Relaxed);
        TERMINATING.store(0, Relaxed);
        CHILD_TRAP.store(CHILD_TRAP_OFF, Relaxed);
        CHILD_EVENTS.store(0, Relaxed);
        if self.interactive_handlers {
            self.interactive_handlers = false;
            reset_caught_signals(&[libc::SIGINT, libc::SIGQUIT, libc::SIGTERM, libc::SIGTSTP]);
        }
        if self.interactive_hup {
            self.interactive_hup = false;
            if !self.ignores(libc::SIGHUP) {
                unsafe {
                    libc::signal(libc::SIGHUP, libc::SIG_DFL);
                }
            }
        }
        if self.entries.ordered.is_empty() {
            return;
        }
        let _ = self.watch_exit(false);
        // Bash exposes the parent list to trap -p until the child changes a trap.
        // Only ignored dispositions and inherited shell handlers remain active.
        let old = std::mem::take(&mut self.entries);
        for &(sig, ref e) in &old.ordered {
            if Self::keep_after_fork(sig, e, errtrace, functrace) {
                let mut child = e.clone();
                if is_os_signal(sig)
                    && child
                        .original
                        .is_some_and(|a| a.sa_sigaction != libc::SIG_IGN)
                {
                    child.original = Some(action(libc::SIG_DFL));
                }
                self.entries.insert(sig, child);
            } else if is_os_signal(sig) && !matches!(sig, libc::SIGKILL | libc::SIGSTOP) {
                unsafe { libc::signal(sig, libc::SIG_DFL) };
            }
        }
        self.refresh_command_observer();
        if self.inherited_listing.is_none() {
            self.inherited_listing = Some(std::rc::Rc::new(old));
        }
    }

    fn keep_after_fork(sig: i32, e: &Entry, errtrace: bool, functrace: bool) -> bool {
        if sig == ERR {
            return errtrace;
        }
        if matches!(sig, RETURN | DEBUG) {
            return functrace;
        }
        sig > 0 && e.command.is_empty()
    }

    fn lists_as_ignored(&self, sig: i32) -> bool {
        if sig == libc::SIGCHLD && INHERITED_CHLD_IGNORED.load(Relaxed) {
            return true;
        }
        let bit = signal_bit(sig);
        // Background commands ignore INT and QUIT internally. A signal already
        // ignored on entry is still visible, as is an explicit empty trap.
        if self.async_resettable & bit != 0 {
            return false;
        }
        if let Some(original) = self.implicit_action(sig) {
            return original.sa_sigaction == libc::SIG_IGN;
        }
        if self.queried_dispositions.get() & bit == 0 {
            let Ok(original) = disposition(sig) else {
                return false;
            };
            let ignored = self.ignored_dispositions.get() & !bit;
            self.ignored_dispositions
                .set(if original.sa_sigaction == libc::SIG_IGN {
                    ignored | bit
                } else {
                    ignored
                });
            self.queried_dispositions
                .set(self.queried_dispositions.get() | bit);
        }
        self.ignored_dispositions.get() & bit != 0
    }

    pub(crate) fn list<'a>(
        &self,
        names: impl ExactSizeIterator<Item = &'a str>,
        out: &mut dyn Write,
        defaults: bool,
        action_only: bool,
        posix: bool,
    ) -> u8 {
        let entries = self.inherited_listing.as_deref().unwrap_or(&self.entries);
        let mut show = |sig, name: &str| {
            let prefix = if posix || sig == 0 || sig >= DEBUG {
                ""
            } else {
                "SIG"
            };
            if let Some(entry) = entries.get(sig) {
                if action_only {
                    return writeln!(out, "{}", entry.command);
                }
                writeln!(
                    out,
                    "trap -- {} {prefix}{name}",
                    crate::word::quote::single_quote(&entry.command)
                )?;
            } else if !action_only && is_os_signal(sig) {
                let ignored = self.lists_as_ignored(sig);
                if defaults || ignored {
                    writeln!(
                        out,
                        "trap -- {} {prefix}{name}",
                        if ignored { "''" } else { "-" }
                    )?;
                }
            }
            Ok::<_, io::Error>(())
        };
        let name_of = |sig| match sig {
            DEBUG => "DEBUG",
            RETURN => "RETURN",
            ERR => "ERR",
            _ => signals().find(|&(_, n)| n == sig).unwrap().0,
        };
        if names.len() == 0 {
            if entries.get(0).is_some() && show(0, "EXIT").is_err() {
                return 1;
            }
            for (name, sig) in signals() {
                if sig > 0
                    && (entries.get(sig).is_some() || !matches!(sig, libc::SIGSTOP | libc::SIGKILL))
                    && show(sig, name).is_err()
                {
                    return 1;
                }
            }
            for &(sig, _) in entries.ordered.iter().filter(|(sig, _)| *sig >= DEBUG) {
                if show(sig, name_of(sig)).is_err() {
                    return 1;
                }
            }
        } else {
            let mut status = 0;
            for s in names {
                let Some(sig) = trap_number(s) else {
                    status = invalid(s);
                    continue;
                };
                if show(sig, name_of(sig)).is_err() {
                    return 1;
                }
            }
            return status;
        }
        0
    }

    pub fn builtin(&mut self, args: &[String], interactive: bool, posix: bool) -> u8 {
        let mut args = args;
        let (mut list, mut actions, mut signals) = (false, false, false);
        while let Some(arg) = crate::builtins::flags::next(&mut args) {
            for flag in arg[1..].bytes() {
                match flag {
                    b'p' => list = true,
                    b'P' => actions = true,
                    b'l' => signals = true,
                    _ => {
                        diagnostic!("trap: {arg}: invalid option");
                        return 2;
                    }
                }
            }
        }
        if actions && (list || args.is_empty()) {
            if list {
                diagnostic!("trap: cannot specify both -p and -P");
            } else {
                diagnostic!("trap: -P requires at least one signal name");
            }
            return 2;
        }
        if signals {
            let mut out = crate::builtins::stdout_for("trap");
            return u8::from(print_signal_table(&mut out).is_err());
        }
        if args.is_empty() {
            let mut out = crate::builtins::listing_stdout("trap");
            let status = self.list(std::iter::empty(), &mut out, list && posix, actions, posix);
            return out.flush().map_or(1, |()| status);
        }
        if list || actions {
            return self.list(
                args.iter().map(String::as_str),
                &mut crate::builtins::stdout_for("trap"),
                list && posix,
                actions,
                posix,
            );
        }
        let (command, signals) = if !args[0].is_empty()
            && args[0].bytes().all(|c| c.is_ascii_digit())
            && trap_number(&args[0]).is_some()
            || !posix && args.len() == 1 && trap_number(&args[0]).is_some()
        {
            ("-", args)
        } else {
            (args[0].as_str(), &args[1..])
        };
        if signals.is_empty() {
            diagnostic!("trap: expected a signal name");
            return 2;
        }
        let mut status = 0;
        for s in signals {
            if let Some(sig) = trap_number(s) {
                if let Err(e) = self.set(sig, command, interactive, posix) {
                    diagnostic!("trap: {s}: {e}");
                    status = 1;
                }
            } else {
                status = invalid(s);
            }
        }
        status
    }
}

fn invalid(s: &str) -> u8 {
    diagnostic!("trap: {s}: invalid signal specification");
    1
}

pub fn hanging_up() -> bool {
    TERMINATING.load(Relaxed) == libc::SIGHUP
}

pub(crate) fn non_child_input_interrupted() -> bool {
    TERMINATING.load(Relaxed) != 0
        || PENDING.load(Relaxed) & !signal_bit(libc::SIGCHLD) != 0
        || TERMINAL_STOP.load(Relaxed)
}

pub(crate) fn input_interrupted() -> bool {
    TERMINATING.load(Relaxed) != 0 || PENDING.load(Relaxed) != 0 || TERMINAL_STOP.load(Relaxed)
}

pub fn pending() -> Option<i32> {
    let mask = PENDING.load(Relaxed);
    (mask != 0).then(|| 1 + mask.trailing_zeros() as i32)
}

pub fn debug(session: &mut Session, status: u8) -> Option<Flow> {
    if !session.traps.debug_handler() {
        return None;
    }
    session.traps.handling_debug = true;
    let result = action_text(session, DEBUG, status);
    session.traps.handling_debug = false;
    match result {
        Flow::Continue(2)
            if session.shopt.extdebug
                && (session.function_depth > 0 || session.source_depth > 0) =>
        {
            Some(Flow::Return(2))
        }
        Flow::Continue(n) if session.shopt.extdebug && n != 0 => Some(Flow::Continue(0)),
        Flow::Continue(_) => None,
        other => Some(other),
    }
}

pub fn returning(session: &mut Session, flow: Flow) -> Flow {
    let status = match flow {
        Flow::Continue(code) => code,
        Flow::Return(_) => session.traps.before_return,
        _ => return flow,
    };
    if !session.traps.return_handler() {
        return flow;
    }
    session.traps.handling_return = true;
    let result = action_text(session, RETURN, status);
    session.traps.handling_return = false;
    match result {
        Flow::Continue(_) => flow,
        other => other,
    }
}

pub fn error(session: &mut Session, status: u8) -> Flow {
    if !session.traps.error_handler() {
        return Flow::Continue(status);
    }
    session.traps.handling_error = true;
    let flow = action_text(session, ERR, status);
    session.traps.handling_error = false;
    match flow {
        Flow::Continue(_) => Flow::Continue(status),
        other => other,
    }
}

// GNU Bash reserves the three numbers immediately following its OS signal table.
fn with_trapsig(
    session: &mut Session,
    sig: i32,
    status: u8,
    run: impl FnOnce(&mut Session) -> Flow,
) -> Flow {
    let number = exposed_number(sig);
    let previous = session.traps.current_action.replace(ActionStatus {
        signal: sig,
        scope_depth: session.function_depth + session.source_depth,
        status,
    });
    let tested = std::mem::take(&mut session.tested_depth);
    let trace = u32::from(sig != 0);
    session.trace_depth += trace;
    let flow = session.with_trap_signal(number, run);
    session.trace_depth -= trace;
    session.tested_depth = tested;
    session.traps.current_action = previous;
    flow
}

fn action_text(session: &mut Session, sig: i32, status: u8) -> Flow {
    let command = session.traps.entries.get(sig).unwrap().command.clone();
    let previous = session.pipe_status.clone();
    let flow = with_trapsig(session, sig, status, |session| {
        crate::input::trap_text(session, sig, &command, status)
    });
    session.pipe_status = previous;
    flow
}

pub fn dispatch(session: &mut Session, status: u8) -> Flow {
    TerminalSignals::stop_pending();
    if TERMINATING.load(Relaxed) != 0 {
        return Flow::Exit(status);
    }
    loop {
        let pending = PENDING.load(Relaxed) & !session.traps.running;
        if pending == 0 {
            break;
        }
        let sig = 1 + pending.trailing_zeros() as i32;
        let bit = signal_bit(sig);
        if PENDING.fetch_and(!bit, Relaxed) & bit == 0 {
            continue;
        }
        if let Some(command) = session.traps.entries.get(sig).map(|e| e.command.clone()) {
            if sig == libc::SIGINT {
                session.input_interrupted = true;
            }
            let count = if sig == libc::SIGCHLD {
                session.jobs.poll();
                session
                    .substitutions
                    .finish(session.substitutions.scope(), &mut session.traps);
                let n = CHILD_EVENTS.swap(0, Relaxed);
                if n == 0 {
                    continue;
                }
                // Children synchronously reaped by the action must not
                // recursively trigger the same action.
                ACTION_CHILDREN.with_borrow_mut(|children| children.clear());
                CHILD_TRAP.store(CHILD_TRAP_RUNNING, Relaxed);
                n
            } else {
                1
            };
            // Reserve the rest of this pending batch for the outer dispatcher.
            // A newly delivered signal can interrupt an action at its next
            // command boundary, even when it has the same number. CHLD
            // callbacks instead drain the statuses already reaped as a batch.
            let previous_running = session.traps.running;
            session.traps.running |= if matches!(sig, libc::SIGCHLD | libc::SIGWINCH) {
                pending
            } else {
                pending & !bit
            };
            let previous = session.pipe_status.clone();
            let previous_line = session.signal_line.replace(1);
            let mut flow = Flow::Continue(status);
            for _ in 0..count {
                let Flow::Continue(last) = flow else { break };
                flow = with_trapsig(session, sig, last, |session| {
                    crate::input::trap_text(session, sig, &command, last)
                });
            }
            session.signal_line = previous_line;
            session.pipe_status = previous;
            session.traps.running = previous_running;
            if sig == libc::SIGCHLD {
                CHILD_TRAP.store(u8::from(session.traps.catches(sig)), Relaxed);
                ACTION_CHILDREN.with_borrow_mut(|children| {
                    children.clear();
                    if children.capacity() >= 512 {
                        children.shrink_to_fit();
                    }
                });
            }
            if !matches!(flow, Flow::Continue(_)) {
                return flow;
            }
        }
    }
    Flow::Continue(status)
}

// Unwind command redirections before EXIT, but run the action before the
// innermost function or source frame loses its arguments and local variables.
pub(crate) fn leaving_scope(session: &mut Session, flow: Flow) -> Flow {
    match flow {
        Flow::Exit(code) => Flow::Exit(exit_action(session, code)),
        other => other,
    }
}

pub(crate) fn exit_action(session: &mut Session, code: u8) -> u8 {
    if session.traps.handling_exit {
        return code;
    }
    let Some(exit) = session.traps.entries.get(0).cloned() else {
        return code;
    };
    session.traps.handling_exit = true;
    // A function or source can unwind before finish_shell takes the signal.
    // Let the whole EXIT action run in that scope, then re-deliver the signal.
    let terminating = TERMINATING.swap(0, Relaxed);
    let _ = session.traps.watch_exit(false);
    let outcome = with_trapsig(session, 0, code, |session| {
        crate::eval_text(session, &exit.command, code)
    });
    if terminating != 0 {
        let _ = TERMINATING.compare_exchange(0, terminating, Relaxed, Relaxed);
    }
    session.traps.handling_exit = false;
    if session.traps.entries.remove(0).is_some() {
        let _ = session.traps.watch_exit(false);
    }
    match outcome {
        Flow::Exit(n) | Flow::Return(n) => n,
        _ => code,
    }
}

pub fn finish(session: &mut Session, code: u8) -> u8 {
    finish_shell(session, code, false)
}

pub(crate) fn finish_shell(session: &mut Session, code: u8, save_history: bool) -> u8 {
    if session.interactive
        && (TERMINATING.load(Relaxed) == libc::SIGHUP || session.login && session.shopt.huponexit)
    {
        session.jobs.hangup();
    }
    let end_stopped = |session: &mut Session, signal: i32| {
        if session.interactive && signal == 0 && TERMINATING.load(Relaxed) == 0 {
            session.jobs.end_stopped();
        }
    };
    if !session.traps.active() && TERMINATING.load(Relaxed) == 0 {
        end_stopped(session, 0);
        if save_history && session.history_enabled {
            crate::history::finish_interactive(session);
        }
        session.jobs.restore_initial_group();
        return code;
    }
    let mut code = match dispatch(session, code) {
        Flow::Exit(n) | Flow::Return(n) => n,
        _ => code,
    };
    let sig = TERMINATING.swap(0, Relaxed);
    code = exit_action(session, code);
    // The EXIT action can still resume a stopped job.
    end_stopped(session, sig);
    if save_history && session.history_enabled {
        crate::history::finish_interactive(session);
    }
    session.jobs.restore_initial_group();
    if sig != 0 {
        unsafe {
            libc::signal(sig, libc::SIG_DFL);
            crate::sys::raise(sig);
            libc::_exit(128 + sig);
        }
    }
    code
}
