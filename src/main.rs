// Diagnostics are best-effort, including when stderr is no longer writable.
macro_rules! stderr_text {
    ($($arg:tt)*) => { crate::write_stderr(format_args!($($arg)*)) };
}

macro_rules! stderr_line {
    () => { stderr_text!("\n") };
    ($($arg:tt)+) => { stderr_text!("{}\n", format_args!($($arg)+)) };
}

thread_local! {
    static SILENCE_STDERR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn stderr_silenced() -> bool {
    SILENCE_STDERR.get()
}

pub(crate) struct SilenceStderr(bool);

impl SilenceStderr {
    pub(crate) fn enter() -> Self {
        Self(SILENCE_STDERR.replace(true))
    }
}

impl Drop for SilenceStderr {
    fn drop(&mut self) {
        SILENCE_STDERR.set(self.0);
    }
}

fn write_stderr(args: std::fmt::Arguments<'_>) {
    if SILENCE_STDERR.get() {
        return;
    }
    if let Some(text) = args.as_str() {
        let _ = std::io::stderr().lock().write_all(text.as_bytes());
    } else {
        let _ = std::io::stderr()
            .lock()
            .write_all(args.to_string().as_bytes());
    }
}

// Keep the prefix and stderr formatter in the cold path; each caller supplies its fields.
macro_rules! diagnostic {
    ($($arg:tt)*) => { crate::print_diagnostic(format_args!($($arg)*)) };
}

#[cold]
#[inline(never)]
fn print_diagnostic(args: std::fmt::Arguments<'_>) {
    stderr_line!("tonari: {args}");
}

mod interactive;
use interactive::{interactive, shell_terminal, terminal_read};
mod alias;
#[cfg(all(target_os = "linux", target_env = "musl"))]
mod allocator;
mod arithmetic;
mod builtins;
mod cli;
mod complete;
mod completion_spec;
mod editor;
mod eval;
mod execute;
mod expansion;
mod history;
mod input;
mod jobs;
#[cfg(target_os = "macos")]
mod macos_allocator;
#[cfg(target_os = "macos")]
pub(crate) use macos_allocator::TransientPages;
// Other platforms keep their ordinary allocator for parser buffers.
#[cfg(not(target_os = "macos"))]
pub(crate) struct TransientPages;
#[cfg(not(target_os = "macos"))]
impl TransientPages {
    #[inline]
    pub(crate) fn buffer(_: usize) -> Self {
        Self
    }

    pub(crate) fn enter(_: bool) -> Self {
        Self
    }
}
mod parser;
mod pattern;
mod prompt;
mod session;
mod shell_time;
mod stack;
mod startup;
use stack::{stack_budget_exceeded, stack_budget_exceeded_at};
mod subshell;
mod sys;
mod temp;
mod test_expression;
mod thread_completion;
mod traps;
use subshell::capture_substitution;
mod word;

use session::Session;
pub(crate) use startup::source_file;
use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use execute::Flow;

use eval::{call_function, execute_program};

fn eval_text(session: &mut Session, source: &str, status: u8) -> Flow {
    if stack_budget_exceeded() {
        diagnostic!("command nesting limit exceeded");
        return Flow::Unwind(1);
    }
    input::text(session, source, status, false, false, None)
}

static INTERRUPTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn interrupted() -> bool {
    INTERRUPTED.swap(false, std::sync::atomic::Ordering::Relaxed)
}
extern "C" fn interrupt(signal: libc::c_int) {
    if signal == libc::SIGINT {
        INTERRUPTED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    if matches!(signal, libc::SIGINT | libc::SIGQUIT) {
        TERMINAL_FLUSHED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

// The terminal discards unread input when it raises SIGINT or SIGQUIT. The
// editor can still read input that arrived after the signal before it handles
// the signal, which Linux allows more often than macOS.
static TERMINAL_FLUSHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) fn terminal_flushed() -> bool {
    TERMINAL_FLUSHED.load(std::sync::atomic::Ordering::Relaxed)
}
pub(crate) fn take_terminal_flush() -> bool {
    TERMINAL_FLUSHED.swap(false, std::sync::atomic::Ordering::Relaxed)
}
pub(crate) fn note_terminal_flush() {
    TERMINAL_FLUSHED.store(true, std::sync::atomic::Ordering::Relaxed);
}

// A foreground interrupt may arrive after the prompt is drawn but before read(2).
// pselect atomically restores the signal mask while waiting for input.
thread_local! {
    static INPUT_DEADLINE: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
}
struct ScopedCell<T: Copy + 'static> {
    slot: &'static std::thread::LocalKey<std::cell::Cell<T>>,
    previous: T,
}

impl<T: Copy + 'static> ScopedCell<T> {
    fn enter(slot: &'static std::thread::LocalKey<std::cell::Cell<T>>, value: T) -> Self {
        Self {
            slot,
            previous: slot.replace(value),
        }
    }
}

impl<T: Copy + 'static> Drop for ScopedCell<T> {
    fn drop(&mut self) {
        self.slot.set(self.previous);
    }
}

fn input_deadline(timeout: Option<std::time::Duration>) -> ScopedCell<Option<std::time::Instant>> {
    ScopedCell::enter(
        &INPUT_DEADLINE,
        timeout.and_then(|t| std::time::Instant::now().checked_add(t)),
    )
}

#[test]
fn nested_deadlines_restore_on_early_return() {
    let outer = input_deadline(Some(std::time::Duration::from_secs(5)));
    let previous = INPUT_DEADLINE.get().unwrap();
    fn cancel() -> Option<()> {
        let _inner = input_deadline(None);
        assert!(input_timeout().is_none());
        None?;
        Some(())
    }
    assert!(cancel().is_none());
    assert_eq!(INPUT_DEADLINE.get(), Some(previous));
    drop(outer);
    assert!(input_timeout().is_none());
}

// Block child notifications before reaping to close the exit-before-sleep race.
// A key, signal or prompt deadline wakes the same wait.
fn wait_for_job_notice(
    session: &mut Session,
    mut display: impl FnMut(&mut Session) -> io::Result<()>,
) -> io::Result<()> {
    let notify = session.jobs.notify && session.jobs.controlling();
    if !(session.has_pending_children() || notify && session.jobs.awaiting_notification())
        || editor::poll_readable(0, 0)
    {
        return Ok(());
    }
    session.traps.child_generation();
    let mask = traps::WaitMask::for_children(0)?;
    loop {
        session.jobs.poll();
        session.substitutions.reap(&mut session.traps);
        if notify && session.jobs.has_notification() {
            display(session)?;
        }
        if !session.has_pending_children()
            || INTERRUPTED.load(std::sync::atomic::Ordering::Relaxed)
            || traps::input_interrupted()
            || mask.input_or_child(input_timeout().as_ref())?
        {
            return Ok(());
        }
    }
}

fn remaining_input_time() -> Option<std::time::Duration> {
    INPUT_DEADLINE
        .get()
        .map(|end| end.saturating_duration_since(std::time::Instant::now()))
}

fn input_timeout() -> Option<libc::timespec> {
    remaining_input_time().map(|left| libc::timespec {
        tv_sec: left.as_secs() as _,
        tv_nsec: left.subsec_nanos() as _,
    })
}

fn main() -> ExitCode {
    execute::fd::restore_standard_at_exec();
    traps::enter_process();
    stack::enter_main();
    let mut args = std::env::args_os().peekable();
    let inherited = if args
        .peek()
        .is_some_and(|arg| execute::hash::image::marked(arg))
    {
        args.next();
        match execute::hash::image::read(&mut args) {
            Ok(state) => Some(state),
            Err(e) => {
                diagnostic!("script image: {e}");
                return ExitCode::from(2);
            }
        }
    } else {
        None
    };
    invoke(&mut args, inherited).into()
}

fn invoke(
    args: &mut dyn Iterator<Item = std::ffi::OsString>,
    script_parent: Option<(execute::hash::Table, u32)>,
) -> u8 {
    use cli::Action;
    let invocation = match cli::parse(args, shell_terminal) {
        Ok(Action::Run(invocation)) => invocation,
        Ok(Action::Version) => {
            return u8::from(
                writeln!(io::stdout().lock(), "tonari {}", env!("CARGO_PKG_VERSION")).is_err(),
            );
        }
        Ok(Action::Help) => {
            return u8::from(writeln!(io::stdout().lock(),
                "Usage: tonari [--login] [--noprofile] [--norc | --rcfile FILE | --init-file FILE] [--posix] [--noediting] [--verbose] [--debugger] [--pretty-print] [-abBCEefhHiklmnpPstTuvx] [-o OPTION] [-O SHOPT] [-c COMMAND [NAME [ARG...]] | -s [ARG...] | FILE [ARG...]]"
            ).is_err());
        }
        Err(e) => {
            diagnostic!("{e}");
            return 2;
        }
    };
    let mut session = Session::default();
    if let Some((parent, depth)) = script_parent {
        session.subshell_depth = depth;
        session.hashes = parent;
    }
    let code = run_invocation(&mut session, invocation);
    // Both callers exit the process after this invocation. The function table
    // owns parsed shell text, which the kernel reclaims in bulk. Coprocesses,
    // substitution endpoints and other session fields still drop normally.
    std::mem::forget(session.functions);
    code
}

fn apply_invocation_options(
    session: &mut Session,
    invocation: &mut cli::Invocation,
    env: &startup::Environment,
) -> Result<(), u8> {
    use cli::Input;
    session.initialize_shell_level(env);
    session.arg0 = env
        .argv0
        .clone()
        .unwrap_or_else(|| std::mem::take(&mut invocation.arg0));
    session.positional =
        crate::session::Positional::owned(std::mem::take(&mut invocation.positional).into_iter());
    session.allexport = invocation.options.allexport;
    session.jobs.notify = invocation.options.notify;
    session.noexec = invocation.options.check;
    if let Some(value) = env.ignore_eof.as_deref() {
        if invocation.interactive {
            session.set_eof_variable(Some(value));
        } else {
            session.ignoreeof = invocation.options.ignoreeof.unwrap_or(false);
        }
    } else if let Some(enabled) = invocation.options.ignoreeof {
        if enabled {
            session.assign("IGNOREEOF", "10");
        } else {
            session.unset_variable("ignoreeof");
            session.unset_variable("IGNOREEOF");
        }
    }
    session.onecmd = invocation.options.onecmd;
    session.xtrace = invocation.options.xtrace;
    session.errexit = invocation.options.errexit;
    session.verbose = invocation.options.verbose;
    session.errtrace = invocation.options.errtrace;
    session.functrace = invocation.options.functrace;
    session.noglob = invocation.options.noglob;
    session.noclobber = invocation.options.noclobber;
    session.hashes.enabled = invocation.options.hashall;
    session.shopt.braceexpand = invocation.options.braceexpand;
    session.nounset = invocation.options.nounset;
    session.pipefail = invocation.options.pipefail;
    session.physical = invocation.options.physical;
    session.keyword = invocation.options.keyword;
    session.shopt.nolog = invocation.options.nolog;
    session.interactive = invocation.interactive;
    session.interactive_invocation = invocation.interactive;
    session.login = invocation.login;
    session.history_enabled = invocation.options.history.unwrap_or(invocation.interactive);
    if let Some(export_histsize) = invocation.options.history_init_export
        && session.get("HISTSIZE").is_none()
        && session.history_capacity.is_none()
    {
        let saved_allexport = session.allexport;
        session.allexport = export_histsize;
        session.assign("HISTSIZE", "500");
        session.allexport = saved_allexport;
    }
    session.histexpand = invocation.options.histexpand.unwrap_or(session.interactive);
    // The selected keymap is also observable in a forced interactive script.
    // Terminal capabilities are checked separately when opening the editor.
    session.vi =
        session.interactive && !invocation.noediting && invocation.options.vi.unwrap_or(false);
    session.emacs =
        session.interactive && !invocation.noediting && invocation.options.emacs.unwrap_or(true);
    if session.vi {
        session.bindings.map = editor::bindings::Keymap::Insert;
    }
    if session.interactive
        && let Err(e) = session.traps.init_hangup()
    {
        diagnostic!("SIGHUP: {e}");
        return Err(1);
    }
    if session.interactive {
        session.jobs.monitor = session.jobs.init(true);
        if !session.jobs.monitor {
            diagnostic!("no job control in this shell");
        }
    } else if invocation.options.monitor == Some(true) {
        // Scripts can explicitly request process groups without owning a tty.
        session.jobs.monitor = true;
        session.jobs.init(false);
    }
    session.command_string = matches!(invocation.input, Input::Command(_));
    session.command_string_option = session.command_string;
    if !invocation.pretty
        && let Input::Command(text) = &mut invocation.input
    {
        if env.execution_string {
            session.assign("BASH_EXECUTION_STRING", text);
        }
        session.execution_string = Some(std::rc::Rc::new(std::mem::take(text)));
    }
    session.command_history_expansion = invocation.options.histexpand == Some(true);
    session.stdin_script = invocation.stdin_flag || matches!(invocation.input, Input::Stdin);
    if invocation.options.entered_posix {
        session.apply_posix_mode(true);
    }
    if let Some(comments) = invocation.options.interactive_comments {
        session.shopt.interactive_comments = comments;
    }
    let inherited_posix = env.posix || env.posix_pedantic;
    if invocation.options.posix.unwrap_or(inherited_posix) && !env.posix {
        session.set_posix(true);
    } else {
        session.apply_posix_mode(inherited_posix);
    }
    session.shopt.progcomp_alias = session.interactive;
    for request in std::mem::take(&mut invocation.options.requests) {
        let code = match request {
            cli::OptionRequest::ListSet(enabled) => {
                session.set(&mut ["set".into(), if enabled { "-o" } else { "+o" }.into()].into())
            }
            cli::OptionRequest::Shopt(enable, Some(name)) => session.startup_shopt(&name, enable),
            cli::OptionRequest::Shopt(true, None) => session.shopt(&[]),
            cli::OptionRequest::Shopt(false, None) => session.shopt(&["-p".into()]),
        };
        if code != 0 {
            return Err(2);
        }
    }
    if env.posix {
        session.apply_posix_mode(true);
    }
    session.inherit_options(env);
    Ok(())
}

fn initialize_interactive_defaults(session: &mut Session) {
    if session.interactive {
        if session.get("PS1").is_none() {
            session.assign("PS1", "tonari$ ");
        }
        if session.get("PS2").is_none() {
            session.assign("PS2", "> ");
        }
        if session.get("HISTFILE").is_none()
            && let Some(home) = session.personal_home()
        {
            let file = if session.posix {
                ".sh_history"
            } else {
                ".bash_history"
            };
            session.assign(
                "HISTFILE",
                &std::path::Path::new(home.as_ref())
                    .join(file)
                    .to_string_lossy(),
            );
        }
    }
}

fn run_invocation(session: &mut Session, mut invocation: cli::Invocation) -> u8 {
    use cli::Input;
    session.started_at = unsafe { crate::sys::time(std::ptr::null_mut()) };
    session.privileged = invocation.options.privileged;
    let changed_ids = match startup::settle_credentials(session.privileged) {
        Ok(changed) => changed,
        Err(e) => {
            diagnostic!("{e}");
            return 126;
        }
    };
    let env = startup::Environment::read(session, changed_ids, &invocation);
    if session.privileged || changed_ids {
        session.unset_variable("CDPATH");
        session.unset_variable("GLOBIGNORE");
    }
    if let Err(code) = apply_invocation_options(session, &mut invocation, &env) {
        return code;
    }
    if invocation.pretty {
        return input::print_script(session, invocation.input);
    }
    initialize_interactive_defaults(session);
    if session.interactive && traps::listen_for_interrupts().is_err() {
        return 1;
    }
    session.startup_errexit_suspended = session.errexit;
    let initialized = startup::initialize(session, &invocation, &env);
    session.startup_errexit_suspended = false;
    let initial = match initialized {
        Flow::Unwind(status)
        | Flow::NextInput(status)
        | Flow::Discard(status)
        | Flow::CompoundRedirect(status)
        | Flow::Continue(status) => status,
        Flow::Return(status) | Flow::Exit(status) => {
            return traps::finish_shell(session, status, true);
        }
        Flow::Break(..) | Flow::LoopContinue(_) => {
            return traps::finish_shell(session, 1, true);
        }
    };
    if (invocation.debugger || session.shopt.extdebug)
        && !invocation.options.check
        && (!session.interactive || !matches!(invocation.input, Input::Stdin))
        && let Flow::Exit(code) = startup::debugger(session)
    {
        return traps::finish_shell(session, code, true);
    }
    if invocation.interactive
        && !matches!(invocation.input, Input::Command(_))
        && session.history_lines().is_empty()
    {
        history::start_interactive(session);
    }
    if invocation.as_sh && !session.posix {
        session.set_posix(true);
    }
    let flow = match invocation.input {
        Input::Command(_) => {
            let text = session.execution_string.clone().unwrap();
            input::text(
                session,
                &text,
                initial,
                true,
                invocation.options.check,
                None,
            )
        }
        Input::File(path) => match startup::open_main_script(session, &path) {
            Ok((file, resolved)) => {
                session.arg0 = path.to_string_lossy().into_owned();
                let path = resolved.unwrap_or(path);
                session.push_source_path(&path);
                session.function_names.push("main".into());
                session.call_lines.push(0);
                input::file_script(session, file, None, initial, invocation.options.check, None)
            }
            Err(e) => {
                diagnostic!("{}: {}", path.display(), builtins::os_message(&e));
                Flow::Continue(if session.exit_on_error() {
                    1
                } else if e.kind() == io::ErrorKind::NotFound {
                    127
                } else {
                    126
                })
            }
        },
        Input::Stdin if invocation.interactive => {
            match interactive(session, initial, !invocation.noediting) {
                Ok(code) => Flow::Continue(code),
                Err(e) => {
                    diagnostic!("{}", builtins::os_message(&e));
                    Flow::Continue(1)
                }
            }
        }
        Input::Stdin => input::stdin_script(session, invocation.options.check, initial),
    };
    let code = match flow {
        Flow::Unwind(s)
        | Flow::CompoundRedirect(s)
        | Flow::NextInput(s)
        | Flow::Discard(s)
        | Flow::Continue(s)
        | Flow::Exit(s)
        | Flow::Return(s) => s,
        Flow::Break(..) | Flow::LoopContinue(_) => 1,
    };
    traps::finish_shell(session, code, true)
}
