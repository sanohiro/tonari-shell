mod redirect;
use redirect::*;
pub(crate) use redirect::{capture_stdout, fd_replaced, open_null_device, path_fd};
mod external;
pub(crate) use external::Environment;
use external::External;
mod builtin;
pub(crate) use builtin::discard_arguments;
use builtin::*;
pub(crate) use builtin::{builtin_names, special_builtin};
mod prepare;
pub(crate) use prepare::PreparedCommand;
use prepare::*;
pub(crate) mod coprocess;
pub(crate) mod fd;
pub(crate) mod hash;
mod named_fd;
pub(crate) mod process_substitution;
use std::path::{Path, PathBuf};
mod here_input;
mod lookup;
pub(crate) use lookup::{Candidate, IgnoredExecutables, check_candidate, describe_words};
pub(crate) use lookup::{check_executable, default_system_path, executable, search_directories};
mod spawn;
pub(crate) use spawn::inherited_env;

use std::cell::Cell;
use std::ffi::{CStr, CString};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::rc::Rc;

use crate::expansion::Expansion;
use crate::parser::{Assignment, Pipeline, Redirect, SimpleCommand, Target, Word};
use crate::session::Session;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Flow {
    Continue(u8),
    CompoundRedirect(u8),
    Discard(u8),
    // Skip the rest of this reader unit independently of errexit.
    NextInput(u8),
    // Abort nested shell input through to the outer reader.
    Unwind(u8),
    Exit(u8),
    Return(u8),
    Break(u32, u8),
    LoopContinue(u32),
}

impl Flow {
    pub(crate) fn finish_input_unit(self) -> Self {
        match self {
            Self::Discard(code) | Self::NextInput(code) => Self::Continue(code),
            other => other,
        }
    }

    pub(crate) fn child_status(self) -> u8 {
        match self {
            Self::Continue(code)
            | Self::CompoundRedirect(code)
            | Self::Exit(code)
            | Self::Return(code)
            | Self::NextInput(code)
            | Self::Discard(code)
            | Self::Unwind(code) => code,
            Self::Break(_, code) => code,
            Self::LoopContinue(_) => 0,
        }
    }
}

fn errno() -> i32 {
    io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

fn write_error(name: &[u8], message: &[u8]) {
    write_error_detail(name, message, b"");
}

#[cold]
fn write_error_detail(name: &[u8], message: &[u8], detail: &[u8]) {
    write_diagnostic(b"tonari: ", name, message, detail);
}

#[cold]
fn write_diagnostic(prefix: &[u8], name: &[u8], message: &[u8], detail: &[u8]) {
    // This can run after fork. Emit the diagnostic in a single write when
    // possible, without buffering, heap allocation or taking a stdio lock.
    let mut buffers = [prefix, name, message, detail, b"\n"].map(|part| libc::iovec {
        iov_base: part.as_ptr().cast_mut().cast(),
        iov_len: part.len(),
    });
    let mut rest = buffers.as_mut_slice();
    while !rest.is_empty() {
        let n = unsafe { libc::writev(2, rest.as_ptr(), rest.len() as libc::c_int) };
        if n < 0 && errno() == libc::EINTR {
            continue;
        }
        if n <= 0 {
            break;
        }
        let mut used = n as usize;
        while let Some(first) = rest.first_mut() {
            if used < first.iov_len {
                first.iov_base = unsafe { first.iov_base.byte_add(used) };
                first.iov_len -= used;
                break;
            }
            used -= first.iov_len;
            rest = &mut rest[1..];
        }
    }
}

fn exec_status(error: i32) -> u8 {
    if error == libc::ENOENT { 127 } else { 126 }
}

// Pipe setup uses standard streams as destinations. Reserve distinct source
// numbers even when Tonari starts with a standard stream already closed.
pub(crate) fn private_fd(fd: OwnedFd) -> io::Result<OwnedFd> {
    if fd.as_raw_fd() >= fd::FIRST_NONSTANDARD {
        return Ok(fd);
    }
    let copy = unsafe {
        libc::fcntl(
            fd.as_raw_fd(),
            libc::F_DUPFD_CLOEXEC,
            crate::execute::fd::FIRST_NONSTANDARD,
        )
    };
    if copy < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { OwnedFd::from_raw_fd(copy) })
}

fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let (read, write) = io::pipe()?;
    #[cfg(target_os = "linux")]
    {
        const TARGET: libc::c_int = 128 * 1024;
        let fd = read.as_raw_fd();
        let capacity = unsafe { libc::fcntl(fd, libc::F_GETPIPE_SZ) };
        // Preserve larger defaults and the reduced capacity used under quota pressure.
        if (64 * 1024..TARGET).contains(&capacity) {
            unsafe { libc::fcntl(fd, libc::F_SETPIPE_SZ, TARGET) };
        }
    }
    Ok((private_fd(read.into())?, private_fd(write.into())?))
}

// Called only after validating a plain builtin whose output may exceed
// PIPE_BUF. This descriptor is private until we start the consumer.
#[inline(never)]
fn reserve_pipe_output(_writer: RawFd, _size: usize) -> bool {
    // Linux packs a single write to an empty pipe into full pages. Check
    // the actual capacity after expansion, including under quota pressure.
    // Only the write end is nonblocking. Never wait for a future reader.
    #[cfg(target_os = "linux")]
    {
        let Ok(size) = libc::c_int::try_from(_size) else {
            return false;
        };
        let mut pending: libc::c_int = 0;
        unsafe {
            libc::fcntl(_writer, libc::F_GETPIPE_SZ) >= size
                && libc::ioctl(_writer, libc::FIONREAD, &mut pending) == 0
                && pending == 0
                && libc::fcntl(_writer, libc::F_SETFL, libc::O_NONBLOCK) == 0
        }
    }
    #[cfg(not(target_os = "linux"))]
    false
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn larger_prefill_requires_an_empty_pipe_with_room() {
    use std::io::{Read, Write};
    let (mut reader, mut writer) = io::pipe().unwrap();
    let fd = writer.as_raw_fd();
    let capacity = unsafe { libc::fcntl(fd, libc::F_GETPIPE_SZ) };
    if capacity <= libc::PIPE_BUF as i32 {
        assert!(!reserve_pipe_output(fd, libc::PIPE_BUF + 1));
        return;
    }
    assert!(!reserve_pipe_output(fd, capacity as usize + 1));
    writer.write_all(b"x").unwrap();
    assert!(!reserve_pipe_output(fd, libc::PIPE_BUF + 1));
    assert_eq!(
        unsafe { libc::fcntl(fd, libc::F_GETFL) } & libc::O_NONBLOCK,
        0
    );
    reader.read_exact(&mut [0]).unwrap();
    let n = capacity as usize;
    assert!(reserve_pipe_output(fd, n));
    assert_ne!(
        unsafe { libc::fcntl(fd, libc::F_GETFL) } & libc::O_NONBLOCK,
        0
    );
    assert_eq!(
        unsafe { libc::fcntl(reader.as_raw_fd(), libc::F_GETFL) } & libc::O_NONBLOCK,
        0
    );
    writer.write_all(&vec![0; n]).unwrap();
}

enum Stage {
    Child(libc::pid_t),
    GroupedChild(libc::pid_t),
    Status(u8),
}

impl Stage {
    fn pid(&self) -> Option<libc::pid_t> {
        match *self {
            Self::Child(pid) | Self::GroupedChild(pid) => Some(pid),
            Self::Status(_) => None,
        }
    }

    fn join_group(&self, launch: &mut crate::jobs::Launch) {
        match *self {
            Self::Child(pid) => launch.parent(pid),
            Self::GroupedChild(pid) => launch.record_child(pid),
            Self::Status(_) => {}
        }
    }
}

fn connect_pipe(
    input: Option<&OwnedFd>,
    output: Option<&OwnedFd>,
    next_reader: Option<&OwnedFd>,
) -> Vec<Action<'static>> {
    let mut setup = Vec::new();
    for (fd, dest) in [(input, 0), (output, 1)] {
        if let Some(fd) = fd {
            setup.push(Action::Dup(fd.as_raw_fd(), dest, None));
            setup.push(Action::Close(fd.as_raw_fd()));
        }
    }
    if let Some(unused) = next_reader {
        setup.push(Action::Close(unused.as_raw_fd()));
    }
    setup
}
pub(crate) fn reset_child_signals() {
    crate::traps::reset_caught_signals(&[libc::SIGINT, libc::SIGQUIT, libc::SIGTERM]);
}

pub(crate) fn process_parameter(name: &str) -> bool {
    matches!(name, "BASHPID" | "RANDOM" | "SRANDOM")
}

fn stage_parameter(name: &str, session: &Session) -> bool {
    if name.starts_with('!') {
        return true;
    }
    let name = name.trim_start_matches('#');
    name == "BASH_SUBSHELL"
        || process_parameter(name)
        || name.contains('[')
        || session.is_nameref(name)
}

fn stage_expansion(word: &Word, session: &Session) -> bool {
    use crate::word::Part;
    let mut pending = Vec::new();
    let mut next = Some(word);
    while let Some(word) = next.take() {
        if let Word::Expanded(parts) | Word::Declaration(parts) = word {
            for part in parts.iter() {
                match part {
                    Part::CurrentSubstitution { .. }
                    | Part::Substitution { .. }
                    | Part::Process { .. }
                    | Part::Arithmetic { .. }
                    | Part::Modify(_) => return true,
                    Part::Parameter { name, .. } | Part::BraceParameter(name)
                        if stage_parameter(name, session) =>
                    {
                        return true;
                    }
                    Part::Alternative(alt)
                        if alt.op == crate::word::Alternative::Assign
                            || stage_parameter(&alt.name, session) =>
                    {
                        return true;
                    }
                    Part::Trim(t) if stage_parameter(&t.name, session) => return true,
                    Part::Nested(child) => {
                        if let Some(previous) = next.replace(child) {
                            pending.push(previous);
                        }
                    }
                    Part::Trim(t) => {
                        if let Some(previous) = next.replace(&t.pattern) {
                            pending.push(previous);
                        }
                    }
                    Part::Alternative(alt) => {
                        if let Some(previous) = next.replace(&alt.word) {
                            pending.push(previous);
                        }
                    }
                    _ => {}
                }
            }
        }
        if next.is_none() {
            next = pending.pop();
        }
    }
    false
}

// Plain here-documents need only parameter lookup and concatenation. Anything
// with escapes, operators or nested shell syntax stays on the Bash parser.
fn plain_here_parts(mut text: &str, mut part: impl FnMut(&str, Option<&str>) -> bool) -> bool {
    while let Some(i) = memchr::memchr3(b'$', b'\\', b'`', text.as_bytes()) {
        if text.as_bytes()[i] != b'$' {
            return false;
        }
        let tail = &text[i + 1..];
        let braced = tail.starts_with('{');
        let name_and_rest = if braced { &tail[1..] } else { tail };
        let len = name_and_rest
            .bytes()
            .take_while(|&b| crate::word::is_name_char(b))
            .count();
        let (name, rest) = name_and_rest.split_at(len);
        if !crate::parser::is_identifier(name)
            || braced && !rest.starts_with('}')
            || !part(&text[..i], Some(name))
        {
            return false;
        }
        text = if braced { &rest[1..] } else { rest };
    }
    part(text, None)
}

// Expanding a pathname or here input establishes the command's bound IFS
// for read. A quoted here-document and a literal fd operation expand no word.
pub(crate) fn expands_read_redirect(redirects: &[Redirect<Word>]) -> bool {
    redirects.iter().any(|r| match r.target {
        Target::HereDoc { expand } => expand && r.word.as_literal() != Some(""),
        Target::Duplicate | Target::MoveWord => r.spelling.is_some(),
        Target::CloseMoved => false,
        _ => true,
    })
}

pub(crate) fn redirection_observable(r: &Redirect<Word>, session: &Session) -> bool {
    if r.variable.is_some() {
        return true;
    }
    stage_expansion(&r.word, session)
        || matches!(r.target, Target::HereDoc { expand: true })
            && r.word.as_literal().is_some_and(|text| {
                !plain_here_parts(text, |_, name| {
                    name.is_none_or(|name| {
                        !stage_parameter(name, session)
                            && (!session.nounset || session.stored_scalar(name).is_some())
                    })
                })
            })
}

// Install each redirection before expanding a later word that may consult the
// filesystem, read an earlier descriptor or fail after an earlier open.
fn isolated_null_redirects(redirects: &[Redirect<Word>]) -> bool {
    redirects.iter().any(|r| r.variable.is_some() || r.fd == 0)
}

fn deferred_redirects(redirects: &[Redirect<Word>], session: &Session) -> bool {
    if redirects.iter().any(|r| r.variable.is_some()) {
        return true;
    }
    let later_expands = redirects
        .iter()
        .skip(1)
        .any(|r| r.word.as_literal().is_none() || redirection_observable(r, session));
    // A list of ordinary paths can use the existing descriptor actions. Opens
    // cannot change a stored scalar, and quotes keep its value in one field.
    later_expands && !redirects.iter().all(|r| {
        if !matches!(r.target, Target::Read | Target::Write | Target::ReadWrite | Target::Clobber | Target::Append) {
            return false;
        }
        match &r.word {
            Word::Literal(_) => true,
            Word::Expanded(parts) => matches!(parts.as_slice(),
                [crate::word::Part::Parameter { name, quoted: true }] if session.stored_scalar(name).is_some()),
            _ => false,
        }
    })
}

fn stage_owns_redirects(cmd: &PreparedCommand, session: &Session, final_command: bool) -> bool {
    final_command
        && !session.posix
        && !session.parenthesized_subshell
        && (session.pipeline_subshell
            || cmd.environment == external::ChildEnvironment::AsyncCommand)
}

// Read ahead only when a newly created pipe feeds a single loop and
// its body cannot consume, redirect or pass on stdin. A pipeline group
// with a later reader, a function override or a trap needs the live fd.
fn private_line_loop(command: &crate::parser::Command, session: &Session) -> bool {
    use crate::parser::{Assignment, CasePattern, Command, Statement};
    use crate::word::Part;
    let Command::While(clause) = command else {
        return false;
    };
    let [test] = &*clause.condition else {
        return false;
    };
    let Some(read) = test.single_stage() else {
        return false;
    };
    let [Word::Literal(name), Word::Literal(flag), Word::Literal(var)] = &*read.words else {
        return false;
    };
    let builtin = |name: &str| {
        !session.functions.contains_key(name) && !session.disabled_builtins.contains(name)
    };
    if name != "read"
        || flag != "-r"
        || !builtin(name)
        || !session.plain_read_target(var)
        || !read.redirects.is_empty()
        || read.compound.is_some()
        || !matches!(&*read.assignments, [(key, Assignment::Scalar(Word::Literal(value)))] if key == "IFS" && value.is_empty())
        || session.traps.active()
        || session.xtrace
        || session.interactive
        || session.is_nameref("TMOUT")
        || session.scalar_setting("TMOUT").is_some()
        || var == "TMOUT"
    {
        return false;
    }
    let safe_word = |word: &Word| match word {
        Word::Literal(_) => true,
        Word::Expanded(parts) => parts.iter().all(|p| match p {
            Part::Text(_) => true,
            Part::Parameter { name, quoted: true } => name == var,
            Part::Trim(t) => {
                t.quoted
                    && t.name == *var
                    && match &t.pattern {
                        Word::Literal(_) => true,
                        Word::Expanded(parts) => parts.iter().all(|p| {
                            matches!(p, Part::Text(_) | Part::Pattern(_) | Part::Unquoted(_))
                        }),
                        _ => false,
                    }
            }
            _ => false,
        }),
        _ => false,
    };
    let output = |stmt: &Statement| {
        matches!(stmt.plain_words(), Some([Word::Literal(cmd), args @ ..])
        if matches!(cmd.as_str(), "echo" | ":" | "true" | "false") && builtin(cmd)
            && args.iter().all(safe_word))
    };
    clause.body.iter().all(|stmt| match &stmt.command {
        Command::Case(c) => {
            safe_word(&c.word)
                && c.arms.iter().all(|arm| {
                    arm.head
                        .patterns()
                        .iter()
                        .all(|p| !matches!(p, CasePattern::Dynamic(..)))
                        && arm.body.iter().all(output)
                })
        }
        _ => output(stmt),
    })
}

// A parenthesized pipeline stage is already the subshell Bash exposes.
fn enter_stage(
    session: &mut Session,
    compound: Option<&crate::parser::Command>,
    launch: crate::jobs::Launch,
    piped: bool,
) {
    if compound.is_some() {
        crate::input::enter_compound_child();
    }
    let explicit = matches!(compound, Some(crate::parser::Command::Subshell(_)));
    session.enter_subshell();
    session.parenthesized_subshell = explicit;
    // A standalone background command can receive /dev/null on stdin without
    // becoming a pipeline stage.
    session.pipeline_subshell = !explicit && !launch.single && piped;
    session.jobs.forked(!explicit && !launch.background);
    if explicit {
        session.command_string = false;
    }
}

fn at_enclosing_depth<T>(
    session: &mut Session,
    stage: bool,
    run: impl FnOnce(&mut Session) -> T,
) -> T {
    session.subshell_depth -= u32::from(stage);
    let result = run(session);
    session.subshell_depth += u32::from(stage);
    result
}

// Expansions that can read stdin or observe the stage PID must run after pipe
// installation. In particular, `printf x | echo "$(cat)"` consumes that pipe.
#[derive(Default)]
struct StagePipes<'a> {
    input: Option<OwnedFd>,
    output: Option<OwnedFd>,
    next_reader: Option<&'a OwnedFd>,
    live_writer: bool,
    keep_pid: bool,
}

fn start_raw(
    mut raw: SimpleCommand<Word>,
    pipes: StagePipes<'_>,
    last_status: u8,
    session: &mut Session,
    launch: crate::jobs::Launch,
) -> io::Result<Stage> {
    if session.keyword {
        separate_keyword_arguments(&mut raw);
    }
    // An assignment can invoke arithmetic through the target's attributes or
    // a nameref, even when its right-hand side is a literal. In the background
    // expansion failures and the subshell depth also belong to a real child.
    let observable = launch.background
        && (!raw.assignments.is_empty()
            || !raw.redirects.is_empty()
            || raw.words.iter().any(|w| w.as_literal().is_none()))
        || raw.assignments.iter().any(|(name, value)| {
            let name = name.strip_suffix('+').unwrap_or(name);
            !matches!(value, Assignment::Scalar(Word::Literal(_)))
                || !crate::parser::is_identifier(name)
                || session.integer(name)
                || session.is_nameref(name)
                || session.readonly(name)
        })
        || !raw.redirects.is_empty() && raw.compound.is_some()
        || needs_ordered_redirects(&raw, session)
        || deferred_redirects(&raw.redirects, session)
        || raw
            .redirects
            .iter()
            .any(|r| redirection_observable(r, session))
        || raw.words.iter().any(|w| stage_expansion(w, session));
    if !observable {
        return match prepare(raw, session, last_status, CommandContext::Pipeline) {
            Ok(mut cmd) => start(&mut cmd, pipes, last_status, session, launch),
            Err(e) => {
                diagnostic!("{e}");
                Ok(Stage::Status(e.status))
            }
        };
    }
    let StagePipes {
        input,
        output,
        next_reader,
        ..
    } = pipes;
    let setup = connect_pipe(input.as_ref(), output.as_ref(), next_reader);
    if !launch.background {
        session.jobs.refresh_snapshot(&mut session.traps);
    }
    let pid = session.fork_shell_then(|session| launch.pipeline_child(&mut session.traps))?;
    if pid == 0 {
        enter_stage(
            session,
            raw.compound.as_deref(),
            launch,
            input.is_some() || output.is_some(),
        );
        coprocess::after_fork(session);
        session.stdin_redirected |= input.is_some();
        let code = if apply(&setup, libc::PIPE_BUF, session) {
            // A foreground pipeline increments BASH_SUBSHELL after word
            // expansion. Asynchronous stages enter that level before expansion.
            let result = if raw.compound.is_some() && !raw.redirects.is_empty() {
                named_fd::compound_stage(raw, session, last_status)
            } else if raw.compound.is_none() && !needs_ordered_redirects(&raw, session) {
                let context = if !launch.background && session.pipeline_subshell {
                    CommandContext::ForegroundStage
                } else {
                    CommandContext::Child
                };
                let prepared = at_enclosing_depth(session, !launch.background, |session| {
                    prepare(raw, session, last_status, context)
                });
                match prepared {
                    Ok(mut cmd) => {
                        if launch.single && launch.background {
                            cmd.environment = external::ChildEnvironment::AsyncCommand;
                        }
                        run_prepared(cmd, None, last_status, true, session)
                    }
                    Err(e) => {
                        e.report("");
                        Ok(e.flow(session))
                    }
                }
            } else if raw.compound.is_none() && !launch.background && session.pipeline_subshell {
                run_ordered(raw, None, last_status, true, session, true)
            } else {
                foreground(std::borrow::Cow::Owned(raw), last_status, true, session)
            };
            match result {
                Ok(flow) => flow.child_status(),
                Err(e) => {
                    diagnostic!("{e}");
                    1
                }
            }
        } else {
            1
        };
        crate::subshell::exit_child(session, code)
    }
    Ok(Stage::Child(pid))
}

// A missing command commonly writes to a tty, log or /dev/null. Those
// descriptors cannot send SIGPIPE. On a pipe/socket (or with observers) a
// real child owns the diagnostic and signal exactly as for a failed exec.
#[cold]
fn parent_reports_exec_error(session: &Session) -> bool {
    if session.traps.observes_commands() {
        return false;
    }
    let mut stat = std::mem::MaybeUninit::uninit();
    if unsafe { libc::fstat(libc::STDERR_FILENO, stat.as_mut_ptr()) } < 0 {
        return errno() == libc::EBADF;
    }
    matches!(
        unsafe { stat.assume_init() }.st_mode & libc::S_IFMT,
        libc::S_IFREG | libc::S_IFCHR
    )
}

fn start(
    cmd: &mut PreparedCommand,
    StagePipes {
        input,
        output,
        next_reader,
        live_writer,
        keep_pid,
    }: StagePipes<'_>,
    last_status: u8,
    session: &mut Session,
    launch: crate::jobs::Launch,
) -> io::Result<Stage> {
    if launch.single && launch.background {
        cmd.environment = external::ChildEnvironment::AsyncCommand;
    }
    let builtin = builtin(cmd, last_status, session).or_else(|| {
        cmd.prepare_missing_hook(session)
            .then_some(Builtin::Function)
    });
    // Numeric exit and constant status builtins do not inspect either pipe end.
    // Keep a real child for job control and observable child-signal traps.
    // Closing the reader at once would send SIGPIPE to a writer that is still
    // starting, as in `(echo a) | true`; Bash's forked reader outlives it.
    if !launch.background
        && launch.group.is_none()
        && !keep_pid
        && !session.traps.observes_commands()
        && cmd.redirects.is_empty()
        && (input.is_some() || output.is_some())
        && !(input.is_some() && live_writer)
        && let Some(Builtin::Exit(status) | Builtin::Status(status)) = builtin
    {
        return Ok(Stage::Status(status));
    }
    // Resolve the stage privately when pipeline or disabled-hash lookup has
    // not populated the parent's table. Leave PATH assignments to the child.
    if builtin.is_none()
        && ((!launch.background
            && launch.group.is_none()
            && (input.is_some() || output.is_some() || cmd.redirects.is_empty()))
            || (launch.background
                && launch.group.is_some()
                && input.is_none()
                && output.is_none()
                && cmd.redirects.is_empty()))
        && cmd.cacheable()
        && !cmd.missing_path
        && !cmd.words[0].contains('/')
        && cmd.cached_path(session, &cmd.words[0]).is_none()
    {
        match hash::search(&cmd.words[0], session) {
            Ok(Some(entry)) => cmd.resolved = Some(entry.path),
            Err(hash::Absent) => cmd.missing_path = true,
            Ok(None) => {}
        }
    }
    // Even the fork fallback needs the same private PATH resolution.
    // posix_spawn has no portable attribute to install SIG_IGN in the child.
    if builtin.is_none() && session.traps.child_ignores_chld() {
        return fork_stage(
            cmd,
            None,
            (input.as_ref(), output.as_ref(), next_reader),
            None,
            last_status,
            session,
            launch,
        );
    }
    let cached = cmd
        .words
        .first()
        .is_some_and(|name| cmd.cached_path(session, name).is_some());
    let merged_pipe = output.as_ref().filter(|_| {
        matches!(cmd.redirects.as_slice(), [r] if r.fd == 2 && r.target == Target::Duplicate && r.word == "1")
    });
    if let Some(builtin) = builtin
        && let Some(writer) = output.as_ref()
        && input.is_none()
        && !launch.background
        && launch.group.is_none()
        && !keep_pid
        && !session.traps.observes_commands()
        && (cmd.redirects.is_empty() || merged_pipe.is_some())
        && let Some(plain) = PlainOutput::new(
            builtin,
            cmd,
            libc::PIPE_BUF,
            // The PS4 expansion can run shell code after pipe creation.
            (!session.xtrace && next_reader.is_some()).then_some(writer),
        )
    {
        use std::io::Write;
        let (bytes, status) = plain.render(session);
        let result = std::fs::File::from(output.unwrap()).write_all(&bytes);
        return Ok(Stage::Status(output_status(&cmd.words[0], result, status)));
    }
    if builtin.is_none()
        && launch.group.is_none()
        && !launch.background
        && (cached || cmd.words[0].contains('/'))
        && let [r] = cmd.redirects.as_slice()
        && r.fd == 0
        && matches!(r.target, Target::HereDoc { .. } | Target::HereString)
        && r.word.len() <= here_input::PIPE_LIMIT
        && let Ok(reader) = here_input::open(r.word.as_bytes(), here_input::PIPE_LIMIT, session)
            .and_then(private_fd)
        && let Ok(pid) = External::new(cmd, session)?.spawn_redirected(
            session,
            &[],
            None,
            Some(&reader),
            output.as_ref(),
        )
    {
        return Ok(Stage::Child(pid));
    }
    if builtin.is_none()
        && launch.group.is_none()
        && !launch.background
        && ((!cmd.redirects.is_empty() && merged_pipe.is_none())
            || input.is_some()
            || output.is_some())
        && (cached || cmd.words[0].contains('/'))
    {
        let copies = (launch.single || session.coprocesses.is_empty())
            && cmd.redirects.iter().all(|r| spawn::dup_source(r).is_some());
        let null = open_null_redirect(&cmd.redirects);
        let opened = null.as_ref().map(|(dest, fd)| (*dest, fd));
        if copies || opened.is_some() {
            let external = External::new(cmd, session)?;
            if let Ok(pid) = external.spawn_redirected(
                session,
                &cmd.redirects,
                opened,
                input.as_ref(),
                output.as_ref(),
            ) {
                return Ok(Stage::Child(pid));
            }
            if opened.is_some() {
                // Preserve this same open file description for ENOEXEC and diagnostics.
                return fork_stage(
                    cmd,
                    builtin,
                    (input.as_ref(), output.as_ref(), next_reader),
                    opened,
                    last_status,
                    session,
                    launch,
                );
            }
        }
    }
    let resolved = cached || cmd.words.first().is_some_and(|name| name.contains('/'));
    if builtin.is_none()
        && (launch.group.is_none()
            || ((launch.background || !session.traps.has_explicit_traps())
                && launch.can_spawn_group()))
        && (!launch.background || launch.group.is_some())
        && resolved
        && input.is_none()
        && output.is_none()
        && cmd.redirects.is_empty()
    {
        match External::new(cmd, session)?.spawn_resolved(None, Some(session), launch) {
            Ok(pid) => {
                #[cfg(target_os = "macos")]
                launch.resume_spawned(pid);
                return Ok(if launch.group.is_some() {
                    Stage::GroupedChild(pid)
                } else {
                    Stage::Child(pid)
                });
            }
            Err(e)
                if e.raw_os_error().is_some_and(|code| {
                    matches!(
                        code,
                        libc::EAGAIN | libc::ENOMEM | libc::EMFILE | libc::ENFILE
                    )
                }) =>
            {
                return Err(e);
            }
            Err(e)
                if launch.group.is_none()
                    && e.raw_os_error() != Some(libc::ENOEXEC)
                    && parent_reports_exec_error(session) =>
            {
                let name = &cmd.words[0];
                let path = cmd
                    .cached_path(session, name)
                    .unwrap_or_else(|| std::path::Path::new(name));
                let code = external::report_exec_error(
                    session,
                    path,
                    false,
                    e.raw_os_error().unwrap_or(libc::EIO),
                );
                return Ok(Stage::Status(code));
            }
            // The child owns ENOEXEC script fallback and observable errors.
            // Recheck the path there to match a racing unlink or replacement.
            Err(_) => {}
        }
    }
    fork_stage(
        cmd,
        builtin,
        (input.as_ref(), output.as_ref(), next_reader),
        None,
        last_status,
        session,
        launch,
    )
}

fn fork_stage(
    cmd: &mut PreparedCommand,
    builtin: Option<Builtin>,
    pipes: (Option<&OwnedFd>, Option<&OwnedFd>, Option<&OwnedFd>),
    opened: Option<(RawFd, &OwnedFd)>,
    last_status: u8,
    session: &mut Session,
    launch: crate::jobs::Launch,
) -> io::Result<Stage> {
    let (input, output, next_reader) = pipes;
    // Opening a FIFO can block until a later pipeline stage starts. Do those
    // opens in a child so the parent can launch the remaining stages first.
    let mut setup = connect_pipe(input, output, next_reader);
    // POSIX EXIT observes the state after command-local redirects are restored.
    // GNU pipeline and asynchronous stages keep them for the terminating action.
    let scoped = (session.posix || !launch.background && input.is_none() && output.is_none())
        && !cmd.redirects.is_empty()
        && builtin.is_some_and(|b| can_install_trap(b, cmd, session));
    if let Some((dest, fd)) = opened {
        setup.push(Action::Dup(fd.as_raw_fd(), dest, None));
        setup.extend(cmd.redirects.iter().skip(1).map(action));
    } else if !scoped {
        setup.extend(actions(cmd));
    }
    let external = builtin
        .is_none()
        .then(|| External::new(cmd, session))
        .transpose()?;
    if builtin.is_some() && !launch.background {
        session.jobs.refresh_snapshot(&mut session.traps);
    }
    // Restore signals caught by the interactive shell before blocking on a file.
    let pid = session.fork_shell_then(|session| launch.pipeline_child(&mut session.traps))?;
    if pid == 0 {
        // External argv and environment are prepared before fork. A shell builtin
        // runs in a child copy of the single-threaded interpreter and may reenter it.
        enter_stage(
            session,
            cmd.compound.as_deref(),
            launch,
            input.is_some() || output.is_some(),
        );
        if !launch.single {
            coprocess::after_fork(session);
        }
        if cmd.missing_hook && !launch.background {
            // The hook has a private execution environment. A normal command
            // search itself does not add a shell-language subshell level.
            session.subshell_depth -= 1;
        }
        session.stdin_redirected |= cmd.redirects.iter().any(|r| r.fd == 0);
        session.stdin_redirected |= input.is_some();
        session.private_line_input = input.is_some()
            && cmd.redirects.is_empty()
            && cmd
                .compound
                .as_deref()
                .is_some_and(|c| private_line_loop(c, session));
        let code = if !apply(&setup, here_pipe_limit(builtin, cmd), session) {
            1
        } else if let Some(external) = external.as_ref() {
            session.traps.export_child_dispositions();
            external.exec_in_child(session)
        } else {
            coprocess::after_fork(session);
            let flow = if scoped {
                run_builtin(builtin.unwrap(), cmd, session, last_status, false).unwrap_or_else(
                    |e| {
                        diagnostic!("{e}");
                        Flow::Continue(1)
                    },
                )
            } else {
                eval_builtin(builtin.unwrap(), cmd, session, last_status, true)
            };
            flow.child_status()
        };
        if cmd.missing_hook {
            session.traps.discard_exit();
        }
        crate::subshell::exit_child(session, code)
    }
    Ok(Stage::Child(pid))
}

pub(super) struct HereCapture {
    exe: External,
    _input: OwnedFd,
    actions: spawn::FileActions,
}

// A redirected capture needs the substitution shell as the utility's
// parent. Build inert arguments before fork so the child does not dirty
// allocator pages cloning the syntax tree and expanding the input.
pub(super) fn prepare_here_capture(
    raw: &SimpleCommand<Word>,
    session: &mut Session,
    last: u8,
) -> Option<HereCapture> {
    let [r] = raw.redirects.as_slice() else {
        return None;
    };
    if r.fd != 0
        || r.variable.is_some()
        || session.noexec
        || session.interactive
        || session.xtrace
        || session.traps.debug_handler()
        || session.traps.error_handler()
        || session.traps.in_action()
        || session.nounset
        || session.pending_path.is_some()
        || session.keyword
        || !raw.keyword_args.is_empty()
        || !raw.words.iter().all(|w| w.as_literal().is_some())
    {
        return None;
    }
    let name = raw.words.first()?.as_literal()?;
    if !can_capture_external(name)
        || session.functions.contains_key(name)
        || session
            .functions
            .contains_key(PreparedCommand::MISSING_HOOK)
    {
        return None;
    }
    // Bound speculative work before cloning any input. An oversized
    // expansion must be performed only once, by the normal child evaluator.
    let mut remaining = libc::PIPE_BUF;
    let mut fits = |text: &str, name: Option<&str>| {
        let n = match name {
            None => 0,
            Some(n)
                if crate::word::is_identifier(n)
                    && crate::subshell::inert_parameter(n, session) =>
            {
                let Some(v) = session.stored_scalar(n) else {
                    return false;
                };
                v.len()
            }
            _ => return false,
        };
        let Some(left) = remaining.checked_sub(text.len() + n) else {
            return false;
        };
        remaining = left;
        true
    };
    match r.target {
        Target::HereString => {
            let small = if let Some(text) = r.word.as_literal() {
                text.len() < libc::PIPE_BUF
            } else {
                fits("\n", Some(r.word.single_parameter()?))
            };
            if !small {
                return None;
            }
        }
        Target::HereDoc { expand } => {
            let body = r.word.as_literal()?;
            if body.len() > libc::PIPE_BUF || expand && !plain_here_parts(body, fits) {
                return None;
            }
        }
        _ => return None,
    }
    if session.has_dynamic_exports()
        || session.substitution_path
        || !session.hashes.enabled
        || session.is_nameref("PATH")
        || session.is_nameref("EXECIGNORE")
        || session.traps.child_ignores_chld()
    {
        return None;
    }
    let mut cmd = prepare(raw.clone(), session, last, CommandContext::Shell).ok()?;
    cmd.environment = external::ChildEnvironment::Inherit;
    let data = cmd.redirects.pop()?.word;
    if data.len() > libc::PIPE_BUF {
        return None;
    }
    if !name.contains('/') && cmd.cached_path(session, name).is_none() {
        cmd.resolved = Some(hash::search(name, session).ok()??.path);
    }
    let exe = External::new(&cmd, session).ok()?;

    let input = here_input::open(data.as_bytes(), here_input::PIPE_LIMIT, session)
        .and_then(private_fd)
        .ok()?;
    let actions = spawn::FileActions::stdin(&input).ok()?;
    // Allocate the reusable _= entry before fork, outside the substitution shell.
    drop(exe.environment_for(exe.spawn_path().ok()?));
    Some(HereCapture {
        exe,
        _input: input,
        actions,
    })
}

impl HereCapture {
    pub(super) fn launch(&self, session: &mut Session) -> Option<u8> {
        let _interrupt = crate::traps::ForegroundInterrupt::new(session, true);
        let pid = self.exe.spawn_image(&self.actions).ok()?;
        Some(wait_foreground(pid, session).unwrap_or_else(|e| {
            diagnostic!("{e}");
            1
        }))
    }
}

// A single external process supplies both the captured bytes and the exit status.
pub(super) fn can_capture_external(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('%') && named_builtin(name, &[], 0).is_none()
}

pub(super) fn capture_external(
    raw: SimpleCommand<Word>,
    session: &mut Session,
    last: u8,
) -> Result<(String, u8), &'static str> {
    let raw_redirections_absent = raw.redirects.is_empty();
    let mut cmd = match prepare(raw, session, last, CommandContext::Child) {
        Ok(cmd) => cmd,
        Err(error) => {
            diagnostic!("{error}");
            return Ok((String::new(), error.status));
        }
    };
    // start resolves pipeline stages privately without mutating the
    // caller's command hash. Do not repeat a failed PATH search here.
    let replaces_shell = raw_redirections_absent && !session.pipeline_subshell;
    if replaces_shell {
        cmd.environment = external::ChildEnvironment::ReplaceShell;
    }
    let (reader, writer) = pipe().map_err(|_| "cannot open command substitution pipe")?;
    // An external-only capture uses its command process as the substitution
    // scope. The command-not-found function must observe that same level.
    session.subshell_depth += 1;
    let stage = start(
        &mut cmd,
        StagePipes {
            output: Some(writer),
            ..Default::default()
        },
        last,
        session,
        Default::default(),
    );
    session.subshell_depth -= 1;
    let pid = match stage.map_err(|_| "cannot launch command substitution")? {
        Stage::Child(pid) | Stage::GroupedChild(pid) => pid,
        Stage::Status(code) => return Ok((String::new(), code)),
    };
    crate::subshell::read_output(std::fs::File::from(reader), pid, session, replaces_shell)
}

#[cfg(test)]
pub(super) fn wait(pid: libc::pid_t) -> io::Result<u8> {
    wait_with_session(pid, &mut Session::default(), false).map(|(status, _)| status)
}

pub(crate) fn wait_foreground(pid: libc::pid_t, session: &mut Session) -> io::Result<u8> {
    let (code, signal) = wait_with_session(pid, session, true)?;
    // Without job control the terminal signals the shell and child together.
    // Consume the shell's copy even when the child handles the interrupt.
    if session.interactive && !session.jobs.controlling() && crate::interrupted() {
        session.jobs.foreground_interrupted |= signal == Some(libc::SIGINT);
    }
    if let Some(sig) = signal {
        crate::traps::ForegroundInterrupt::child_signaled(sig);
        let command = session.current_command.as_ref().map_or("", |c| c.text());
        session.jobs.report_signal(sig, command);
    }
    Ok(code)
}

pub(super) fn wait_with_session(
    pid: libc::pid_t,
    session: &mut Session,
    foreground: bool,
) -> io::Result<(u8, Option<i32>)> {
    let watch = foreground && session.traps.watches_termination() || session.has_pending_children();
    let mask = if watch {
        // Install the counting SIGCHLD handler before the mask's plain wake-up
        // handler can take its place, so the job scan below can be skipped.
        session.traps.child_generation();
        Some(crate::traps::WaitMask::watch_children(&session.traps)?)
    } else {
        None
    };
    loop {
        // Collect the foreground child first: its own SIGCHLD must not make
        // every command walk the background table, where each live job
        // costs a waitpid(2).
        let event = if watch {
            crate::traps::child_event(pid, libc::WNOHANG)?
        } else {
            crate::traps::child_event_unless_ending(pid)?
        };
        match event {
            Some(crate::traps::ChildEvent::Signaled(sig)) => {
                return Ok((crate::traps::signal_status(sig), Some(sig)));
            }
            Some(crate::traps::ChildEvent::Exited(code)) => return Ok((code, None)),
            _ => {}
        }
        if mask.is_some() {
            session.jobs.poll_changes(&mut session.traps);
            session.substitutions.reap(&mut session.traps);
        }
        let signal = if foreground {
            crate::traps::terminating_signal()
        } else {
            crate::traps::ending_signal()
        };
        if let Some(signal) = signal {
            return Ok((crate::traps::signal_status(signal), None));
        }
        let Some(mask) = &mask else { continue };
        // SIGCHLD stays blocked here, so an exit during the scan wakes this at once.
        mask.suspend();
    }
}

pub(crate) fn parameter(session: &Session, last_status: u8, name: &str) -> Option<String> {
    match name {
        "?" => Some(last_status.to_string()),
        "$" => Some(session.shell_pid().to_string()),
        "!" => session.last_background.map(|pid| pid.to_string()),
        "-" => Some(session.option_flags()),
        "0" => Some(session.arg0.clone()),
        _ => session.get(name),
    }
}

pub(crate) fn trace_line(session: &mut Session, status: u8, append: impl FnOnce(&mut String)) {
    let mut line = trace_prefix(session, status);
    append(&mut line);
    line.push('\n');
    write_trace(session, line.as_bytes());
}

#[inline(never)]
fn trace_prefix(session: &mut Session, status: u8) -> String {
    let prefix = session.get("PS4").unwrap_or_default();
    session.xtrace = false;
    let mut line = crate::prompt::render_text(session, prefix, status);
    session.xtrace = true;
    let levels = session.trace_depth + session.source_depth;
    if levels > 0
        && let Some(first) = line.chars().next()
    {
        let mut nested = String::with_capacity(line.len() + first.len_utf8() * levels as usize);
        nested.extend(std::iter::repeat_n(first, levels as usize));
        nested.push_str(&line);
        line = nested;
    }
    line
}

#[inline(never)]
fn write_trace(session: &Session, mut data: &[u8]) {
    let fd = session
        .trace_fd
        .filter(|&fd| !fd::is_private(fd))
        .unwrap_or(2);
    while !data.is_empty() {
        let n = unsafe { libc::write(fd, data.as_ptr().cast(), data.len()) };
        if n > 0 {
            data = &data[n as usize..];
        } else if n == 0 || errno() != libc::EINTR {
            break;
        }
    }
}

pub(crate) fn trace_descriptor(value: &str) -> Option<RawFd> {
    let fd = value
        .trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '\x0b')
        .parse::<RawFd>()
        .ok()?;
    usable_trace_fd(fd).then_some(fd)
}

pub(crate) fn usable_trace_fd(fd: RawFd) -> bool {
    fd >= 0 && !fd::is_private(fd) && unsafe { libc::fcntl(fd, libc::F_GETFD) } >= 0
}

pub(crate) fn trace_word(word: &str) -> std::borrow::Cow<'_, str> {
    if word == "'" {
        return "\\'".into();
    }
    if word.bytes().any(|b| b.is_ascii_control()) {
        return String::from_utf8(crate::word::quote::ansi_quote(word.as_bytes(), false))
            .unwrap()
            .into();
    }
    if !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_alphanumeric() || "_+-/:.,=@%".contains(c))
    {
        return word.into();
    }
    crate::word::quote::single_quote(word).into()
}

pub fn run(
    pipeline: Pipeline<Word>,
    last_status: u8,
    replace: bool,
    session: &mut Session,
) -> io::Result<Flow> {
    run_pipeline(pipeline, last_status, replace, session, false)
}

fn job_label(
    pipeline: &[SimpleCommand<Word>],
    background: bool,
    session: &Session,
) -> Option<String> {
    // Literal arguments survive preparation, except for lookup prefixes.
    // Build their job label only if a foreground child is actually launched.
    if !background && !session.jobs.controlling() {
        return None;
    }
    if let Some(location) = &session.current_command {
        return Some(location.text().to_owned());
    }
    if !background
        && let [cmd] = pipeline
        && cmd.assignments.is_empty()
        && !matches!(
            cmd.words.first().and_then(Word::as_literal),
            Some("command" | "builtin")
        )
        && cmd.words.iter().all(|w| w.as_literal().is_some())
    {
        return None;
    }
    let mut label = String::new();
    for (stage, cmd) in pipeline.iter().enumerate() {
        if stage != 0 {
            label.push_str(" | ");
        }
        for (i, word) in cmd.words.iter().enumerate() {
            if i != 0 {
                label.push(' ');
            }
            label.push_str(word.as_literal().unwrap_or("command"));
        }
    }
    Some(label)
}

// In sh mode a regular command installs its redirects after argument expansion
// and before expanding its assignment prefixes (POSIX 2.9.1.1).
fn needs_ordered_redirects(raw: &SimpleCommand<Word>, session: &Session) -> bool {
    if !session.posix
        || raw.redirects.is_empty()
        || raw.assignments.is_empty()
        || raw.words.is_empty()
    {
        return false;
    }
    if let Some(name) = raw.words[0].as_literal() {
        if special_builtin(name) {
            return false;
        }
        // An infallible literal prefix only becomes visible during dispatch.
        // With literal file redirects the ordinary route has the same effects.
        if !session.xtrace
            && raw.words[1..].iter().all(|w| w.as_literal().is_some())
            && raw.assignments.iter().all(|(key, value)| {
                matches!(value, Assignment::Scalar(Word::Literal(_)))
                    && crate::parser::is_identifier(key)
                    && !session.is_nameref(key)
                    && !session.integer(key)
                    && !session.readonly(key)
            })
            && raw.redirects.iter().all(|r| {
                r.variable.is_none()
                    && matches!(
                        r.target,
                        Target::Read
                            | Target::Write
                            | Target::Clobber
                            | Target::Append
                            | Target::ReadWrite
                    )
                    && r.word.as_literal().is_some()
            })
        {
            return false;
        }
    }
    true
}

fn run_ordered(
    mut raw: SimpleCommand<Word>,
    name: Option<String>,
    status: u8,
    replace: bool,
    session: &mut Session,
    foreground_stage: bool,
) -> io::Result<Flow> {
    let captured = Cell::new(None);
    let words = at_enclosing_depth(session, foreground_stage, |session| {
        expand_command_words(&mut raw, session, status, &captured)
    });
    let (words, marked) = match words {
        Ok(words) => words,
        Err(e) => {
            e.report("");
            return Ok(e.flow(session));
        }
    };
    let (skip, search, default_path) = lookup::scan_prefix(&words, lookup::Search::Normal, session);
    if search != lookup::Search::BuiltinsOnly && words.get(skip).is_some_and(|w| w.starts_with('%'))
    {
        raw.redirects.clear();
    }
    let redirects = if words.first().is_some_and(|w| !special_builtin(w)) {
        std::mem::take(&mut raw.redirects)
    } else {
        Vec::new()
    };
    // An external utility expands its redirection operands in a child
    // environment. Only dynamic operands can expose that distinction.
    let child_redirects = redirects
        .iter()
        .any(|r| r.word.as_literal().is_none() || redirection_observable(r, session))
        && {
            builtin_words(&words[skip..], search, 0, status, session, || {
                session.search_path(&[])
            })
            .is_none()
        };
    if child_redirects {
        let mut launch = session.jobs.launch(false, true);
        let _ = hash::resolve_name(
            session,
            &words[skip],
            default_path,
            raw.assignments.iter().any(|(key, _)| key == "PATH"),
        );
        let _interrupt = crate::traps::ForegroundInterrupt::new(session, !replace);
        let pid = session.fork_shell_then(|session| launch.pipeline_child(&mut session.traps))?;
        if pid != 0 {
            launch.parent(pid);
            session.last_argument = words.last().cloned();
            return if launch.group.is_some() {
                session
                    .jobs
                    .finish(
                        launch,
                        vec![Ok(pid)],
                        name.unwrap_or_else(|| words.join(" ")),
                        Box::default(),
                        false,
                        &mut session.pipe_status,
                    )
                    .map(|(code, _)| Flow::Continue(code))
            } else {
                wait_foreground(pid, session).map(Flow::Continue)
            };
        }
        session.jobs.forked(false);
    }
    let read_redirect_word = session.prefix_ifs.is_some() && expands_read_redirect(&redirects);
    let mut scope = named_fd::Scope::command(child_redirects);
    scope.enclosing_depth = foreground_stage && child_redirects;
    let result = scope.with_redirects(
        redirects,
        session,
        status,
        &captured,
        |_, flow, _| flow,
        |session| {
            // The child's redirections can name a coprocess fd such as
            // `<&${COPROC[0]}`, so close the inherited copies only after them.
            if child_redirects {
                coprocess::after_fork(session);
            }
            let context = if foreground_stage && !words.first().is_some_and(|w| w.starts_with('%'))
            {
                CommandContext::ForegroundStage
            } else {
                CommandContext::Shell
            };
            let prepared = at_enclosing_depth(session, foreground_stage, |session| {
                prepare_expanded(raw, (words, marked), session, status, context, &captured)
            });
            let mut cmd = match prepared {
                Ok(cmd) => cmd,
                Err(e) => {
                    e.report("");
                    return Ok((e.flow(session), false));
                }
            };
            cmd.read_redirect_word |= read_redirect_word;
            let exec = matches!(builtin(&cmd, status, session), Some(Builtin::Exec));
            let flow = run_prepared(cmd, name, status, replace || child_redirects, session)?;
            let commit = exec && matches!(flow, Flow::Continue(0));
            Ok((flow, commit))
        },
    );
    if child_redirects {
        let code = result
            .unwrap_or_else(|e| {
                diagnostic!("{}", crate::builtins::os_message(&e));
                Flow::Continue(1)
            })
            .child_status();
        crate::subshell::exit_child(session, code);
    }
    result
}

fn run_prepared(
    mut cmd: PreparedCommand,
    name: Option<String>,
    last_status: u8,
    replace: bool,
    session: &mut Session,
) -> io::Result<Flow> {
    if !replace {
        cmd.environment = external::ChildEnvironment::Inherit;
    } else if session.function_depth != 0
        && matches!(
            cmd.compound.as_deref(),
            Some(crate::parser::Command::Group(_))
        )
    {
        cmd.environment = external::ChildEnvironment::AsyncCommand;
    }
    if cmd.search == lookup::Search::JobSpec {
        let flow = crate::jobs::dispatch(&cmd.words, session, last_status);
        session.last_argument = cmd.words.pop();
        return Ok(flow);
    }
    let simple = cmd.compound.is_none();
    if !cmd.deferred_redirects.is_empty() {
        let last = simple.then(|| cmd.words.last().cloned().unwrap_or_default());
        let launch = session.jobs.launch(false, true);
        let result = named_fd::run(cmd, session, last_status, replace, launch);
        if let Some(last) = last {
            session.last_argument = Some(last)
        }
        return result;
    }
    let selected = builtin(&cmd, last_status, session);
    // Functions and set can consume argv before $_ is updated.
    let saved = matches!(selected, Some(Builtin::Function | Builtin::Set))
        .then(|| cmd.words.last().cloned())
        .flatten();
    let result = if let Some(builtin) = selected {
        run_builtin(builtin, &mut cmd, session, last_status, replace)
    } else {
        run_external(&mut cmd, name, last_status, replace, session)
    };
    if simple {
        session.last_argument = Some(saved.or_else(|| cmd.words.pop()).unwrap_or_default());
    }
    result
}

fn run_external(
    cmd: &mut PreparedCommand,
    name: Option<String>,
    last_status: u8,
    replace: bool,
    session: &mut Session,
) -> io::Result<Flow> {
    // A foreground builtin runs in this shell. Snapshot terminal modes
    // only when preparing to hand the terminal to a child process.
    let _interrupt = crate::traps::ForegroundInterrupt::new(session, !replace);
    let mut launch = session.jobs.launch(false, true);
    if !replace {
        let resolution = if !session.hashes.enabled
            && session
                .command_watch
                .as_ref()
                .is_some_and(|w| w.matches(session, &cmd.words[0]))
            && !lookup::path_unset(&lookup::path(cmd, session), cmd, session)
        {
            // Use the result for this launch only. set +h still leaves the
            // persistent command hash untouched.
            hash::search(&cmd.words[0], session).map(|hit| hit.map(|e| e.path))
        } else {
            hash::resolve_command(session, cmd)
        };
        match resolution {
            Ok(path) => cmd.resolved = path,
            Err(hash::Absent) => {
                let searched = !lookup::path_unset(&lookup::path(cmd, session), cmd, session);
                if searched
                    && session
                        .functions
                        .contains_key(PreparedCommand::MISSING_HOOK)
                {
                    cmd.select_missing_hook();
                } else {
                    if searched {
                        cmd.missing_path = true;
                        if session
                            .command_watch
                            .as_ref()
                            .is_some_and(|w| w.matches(session, &cmd.words[0]))
                        {
                            session.command_watch.as_mut().unwrap().missed = true;
                        }
                    }
                    if launch.group.is_none() && !session.traps.observes_commands() {
                        if cmd.redirects.is_empty() && parent_reports_exec_error(session) {
                            let code = external::report_exec_error(
                                session,
                                std::path::Path::new(&cmd.words[0]),
                                searched,
                                libc::ENOENT,
                            );
                            return Ok(Flow::Continue(code));
                        }
                        let writes_null = |r: &Redirect| {
                            matches!(r.target, Target::Write | Target::Clobber | Target::Append)
                        };
                        let null_discard = matches!(
                            cmd.redirects.as_slice(),
                            [r] if r.fd == 2 && writes_null(r)
                        ) || matches!(
                            cmd.redirects.as_slice(),
                            [a, b]
                                if a.fd == 1
                                    && writes_null(a)
                                    && b.fd == 2
                                    && b.target == Target::Duplicate
                                    && b.word == "1"
                        );
                        if null_discard && has_null_redirect(&cmd.redirects) {
                            return Ok(Flow::Continue(127));
                        }
                        if matches!(cmd.redirects.as_slice(), [r] if r.fd == 1 && writes_null(r))
                            && has_null_redirect(&cmd.redirects)
                            && parent_reports_exec_error(session)
                        {
                            let code = external::report_exec_error(
                                session,
                                std::path::Path::new(&cmd.words[0]),
                                searched,
                                libc::ENOENT,
                            );
                            return Ok(Flow::Continue(code));
                        }
                    }
                    // A child owns diagnostics that may receive SIGPIPE or be observed.
                }
            }
        }
    }
    if replace && launch.group.is_none() && !cmd.prepare_missing_hook(session) {
        let environment =
            if cmd.redirects.is_empty() && session.jobs.is_empty() && !session.pipeline_subshell {
                external::ChildEnvironment::ReplaceShell
            } else {
                cmd.environment
            };
        let executable = External::for_words(cmd, session, &cmd.words, None, environment)?;
        return Ok(Flow::Continue(
            if apply(&actions(cmd), here_input::PIPE_LIMIT, session) {
                let saved = session
                    .traps
                    .child_ignores_chld()
                    .then(|| crate::traps::disposition(libc::SIGCHLD).ok())
                    .flatten();
                session.traps.export_child_dispositions();
                let code = executable.exec(
                    session,
                    cmd.assignments.is_empty() && cmd.redirects.is_empty(),
                );
                if let Some(action) = saved {
                    unsafe {
                        libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut());
                    }
                }
                code
            } else {
                1
            },
        ));
    }
    let stage = start(cmd, StagePipes::default(), last_status, session, launch)?;
    let status = match stage {
        Stage::Child(pid) | Stage::GroupedChild(pid) if launch.group.is_some() => {
            stage.join_group(&mut launch);
            session
                .jobs
                .finish(
                    launch,
                    vec![Ok(pid)],
                    name.unwrap_or_else(|| cmd.words.join(" ")),
                    Box::default(),
                    session.pipefail,
                    &mut session.pipe_status,
                )?
                .0
        }
        Stage::Child(pid) | Stage::GroupedChild(pid) => wait_foreground(pid, session)?,
        Stage::Status(code) => code,
    };
    Ok(Flow::Continue(status))
}

fn foreground(
    mut raw: std::borrow::Cow<'_, SimpleCommand<Word>>,
    last_status: u8,
    replace: bool,
    session: &mut Session,
) -> io::Result<Flow> {
    if session.keyword {
        separate_keyword_arguments(raw.to_mut());
    }
    if raw.words.is_empty() && raw.redirects.is_empty() && raw.compound.is_none() && !session.xtrace
    {
        let assigned = match raw.assignments.as_slice() {
            [] => true,
            [(key, Assignment::Scalar(word))] => assign_existing_word(session, key, word),
            _ => false,
        };
        if assigned {
            session.last_argument = Some(String::new());
            return Ok(Flow::Continue(0));
        }
    }
    prepared_foreground(raw, last_status, replace, session)
}

fn prepared_foreground(
    raw: std::borrow::Cow<'_, SimpleCommand<Word>>,
    last_status: u8,
    replace: bool,
    session: &mut Session,
) -> io::Result<Flow> {
    // A redirected command in a substitution has its own process. Its
    // signal status is returned normally by the enclosing substitution.
    let replace = replace && (!session.substitution_shell || raw.redirects.is_empty());
    let name = job_label(std::slice::from_ref(raw.as_ref()), false, session);
    if needs_ordered_redirects(&raw, session) {
        return run_ordered(raw.into_owned(), name, last_status, replace, session, false);
    }
    let prepared = match raw {
        std::borrow::Cow::Borrowed(stage)
            if stage.compound.is_none()
                && stage.assignments.is_empty()
                && stage.redirects.is_empty()
                && (!session.posix || stage.keyword_args.is_empty()) =>
        {
            prepare::borrowed_arguments(&stage.words, session, last_status)
        }
        _ => prepare(
            raw.into_owned(),
            session,
            last_status,
            CommandContext::Shell,
        ),
    };
    let cmd = match prepared {
        Ok(cmd) => cmd,
        Err(e) => {
            e.report("");
            return Ok(e.flow(session));
        }
    };
    run_prepared(cmd, name, last_status, replace, session)
}

fn lastpipe(
    raw: SimpleCommand<Word>,
    incoming: OwnedFd,
    last_status: u8,
    session: &mut Session,
) -> io::Result<Flow> {
    let pipe = Action::Dup(incoming.as_raw_fd(), 0, None);
    let saved = SavedFd::capture(&pipe, std::slice::from_ref(&pipe))?;
    duplicate(incoming.as_raw_fd(), 0)?;
    drop(incoming);
    let was_redirected = std::mem::replace(&mut session.stdin_redirected, true);
    let was_replaced = std::mem::take(&mut session.stdin_replaced);
    let outer_wait = std::mem::replace(&mut session.jobs.waiting_lastpipe, true);
    let result = foreground(std::borrow::Cow::Owned(raw), last_status, false, session);
    session.jobs.waiting_lastpipe = outer_wait;
    if !session.stdin_replaced {
        session.stdin_redirected = was_redirected;
        saved.restore(0)?;
    }
    session.stdin_replaced |= was_replaced;
    result
}

pub(crate) fn literal_assignment(
    session: &mut Session,
    text: &str,
    end: usize,
    status: u8,
    tail: bool,
) -> io::Result<Flow> {
    session.with_substitution_path(true, |session| {
        if let Some(flow) = crate::traps::debug(session, status) {
            return Ok(flow);
        }
        let key = &text[..end];
        let value = &text[end + 1..];
        if !session.xtrace && session.assign_existing_literal(key, value) {
            session.last_argument = Some(String::new());
            return Ok(Flow::Continue(0));
        }
        scalar_command(
            key.to_owned(),
            Word::Literal(value.into()),
            status,
            tail,
            session,
        )
    })
}

pub(crate) fn run_array_assignment(
    name_len: usize,
    init: std::borrow::Cow<'_, (crate::parser::ArrayItems<Word>, crate::parser::Location)>,
    last_status: u8,
    session: &mut Session,
) -> io::Result<Flow> {
    session.with_substitution_path(true, |session| {
        if let Some(flow) = crate::traps::debug(session, last_status) {
            return Ok(flow);
        }
        if !session.xtrace
            && let Some(base) = init.1.text()[..name_len].strip_suffix('+')
            && let Some(word) = init.0.single_plain_word()
            && let Some(value) = word.as_literal().or_else(|| {
                let Word::Expanded(parts) = word else {
                    return None;
                };
                match parts.as_slice() {
                    [crate::word::Part::Parameter { name, quoted: true }]
                        if crate::word::is_identifier(name) =>
                    {
                        session.referenced_scalar(name)
                    }
                    _ => None,
                }
            })
        {
            let pushed = {
                let mut bytes = [0u8; 128];
                if value.len() <= bytes.len() {
                    let len = value.len();
                    bytes[..len].copy_from_slice(value.as_bytes());
                    session.push_existing_indexed(base, std::str::from_utf8(&bytes[..len]).unwrap())
                } else {
                    let owned = value.to_owned();
                    session.push_existing_indexed(base, &owned)
                }
            };
            if pushed {
                session.last_argument = Some(String::new());
                return Ok(Flow::Continue(0));
            }
        }
        let (items, source) = init.into_owned();
        if session.xtrace {
            trace_line(session, last_status, |out| out.push_str(source.text()));
        }
        let name = &source.text()[..name_len];
        let key = name.strip_suffix('+').unwrap_or(name);
        let captured = std::cell::Cell::new(None);
        let mut exp = Expansion::with_assignments(session, last_status, &captured, &mut [], true);
        match exp.assign_array(key, key.len() != name.len(), items) {
            Ok(()) => {
                session.last_argument = Some(String::new());
                Ok(Flow::Continue(captured.get().unwrap_or(0)))
            }
            Err(error) => {
                error.report("");
                Ok(error.flow(session))
            }
        }
    })
}

pub(crate) fn run_scalar(
    pair: std::borrow::Cow<'_, (String, Word)>,
    last_status: u8,
    replace: bool,
    session: &mut Session,
) -> io::Result<Flow> {
    session.with_substitution_path(true, |session| {
        if let Some(flow) = crate::traps::debug(session, last_status) {
            return Ok(flow);
        }
        if !session.xtrace && assign_existing_word(session, &pair.0, &pair.1) {
            session.last_argument = Some(String::new());
            return Ok(Flow::Continue(0));
        }
        let (key, word) = pair.into_owned();
        scalar_command(key, word, last_status, replace, session)
    })
}

fn scalar_command(
    key: String,
    word: Word,
    last_status: u8,
    replace: bool,
    session: &mut Session,
) -> io::Result<Flow> {
    let command = SimpleCommand {
        assignments: vec![(key, Assignment::Scalar(word))],
        ..Default::default()
    };
    prepared_foreground(
        std::borrow::Cow::Owned(command),
        last_status,
        replace,
        session,
    )
}

fn expand_simple_key<'a>(
    session: &Session,
    raw: &'a str,
    buf: &'a mut [u8; 128],
    allow_quotes: bool,
) -> Option<&'a str> {
    if raw.is_empty() || raw.contains(['\\', '`', '[', ']']) {
        return None;
    }
    if allow_quotes && let Some(quoted) = raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\''))
    {
        return (!quoted.contains('\'') && !quoted.is_empty()).then_some(quoted);
    }
    let body = if allow_quotes
        && let Some(quoted) = raw.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
    {
        if quoted.contains('"') {
            return None;
        }
        quoted
    } else if raw.contains(['"', '\'']) || raw.starts_with('~') {
        return None;
    } else {
        raw
    };
    let Some((prefix, rest)) = body.split_once('$') else {
        return (!body.is_empty()).then_some(body);
    };
    if rest.contains('$') {
        return None;
    }
    let (var_name, suffix) = if let Some(inner) = rest.strip_prefix('{') {
        inner.split_once('}')?
    } else {
        let end = rest
            .bytes()
            .position(|b| !crate::word::is_name_char(b))
            .unwrap_or(rest.len());
        (&rest[..end], &rest[end..])
    };
    if !crate::word::is_identifier(var_name) {
        return None;
    }
    let val = session.referenced_scalar(var_name)?;
    let total = prefix.len() + val.len() + suffix.len();
    if total == 0 || total > buf.len() {
        return None;
    }
    buf[..prefix.len()].copy_from_slice(prefix.as_bytes());
    buf[prefix.len()..prefix.len() + val.len()].copy_from_slice(val.as_bytes());
    buf[prefix.len() + val.len()..total].copy_from_slice(suffix.as_bytes());
    std::str::from_utf8(&buf[..total]).ok()
}

enum SimpleTrim<'a> {
    Exact(&'a str),
    Wildcard(&'a str),
}

fn simple_trim_needle<'a>(
    pattern: &'a Word,
    prefix: bool,
    buf: &'a mut [u8; 64],
) -> Option<SimpleTrim<'a>> {
    if let Word::Literal(s) = pattern {
        return Some(SimpleTrim::Exact(s));
    }
    let Word::Expanded(parts) = pattern else {
        return None;
    };
    use crate::word::Part;
    if parts.is_empty() {
        return None;
    }
    let mut len = 0usize;
    let mut star_seen = false;
    for (idx, part) in parts.iter().enumerate() {
        let chunk = match part {
            Part::Text(s) => {
                if s.is_empty() {
                    continue;
                }
                if !prefix && star_seen {
                    return None;
                }
                s.as_str()
            }
            Part::Pattern(s) | Part::Unquoted(s) => {
                if s.contains(['?', '[', '\\', '(']) {
                    return None;
                }
                if s.contains('*') {
                    let rest = if prefix && len == 0 && !star_seen {
                        s.strip_prefix('*')?
                    } else if !prefix && idx + 1 == parts.len() && !star_seen {
                        s.strip_suffix('*')?
                    } else {
                        return None;
                    };
                    if rest.contains('*') {
                        return None;
                    }
                    star_seen = true;
                    rest
                } else {
                    if !prefix && star_seen {
                        return None;
                    }
                    s.as_str()
                }
            }
            _ => return None,
        };
        if len + chunk.len() > buf.len() {
            return None;
        }
        buf[len..len + chunk.len()].copy_from_slice(chunk.as_bytes());
        len += chunk.len();
    }
    let needle = std::str::from_utf8(&buf[..len]).ok()?;
    Some(if star_seen {
        SimpleTrim::Wildcard(needle)
    } else {
        SimpleTrim::Exact(needle)
    })
}

fn plain_word_text(word: &Word) -> Option<&str> {
    match word {
        Word::Literal(s) => Some(s),
        Word::Expanded(parts) => match parts.as_slice() {
            [] => Some(""),
            [crate::word::Part::Text(s) | crate::word::Part::Unquoted(s)] => Some(s),
            _ => None,
        },
        _ => None,
    }
}

fn plain_slice_bound(session: &Session, word: &Word) -> Option<i64> {
    let raw = plain_word_text(word)
        .or_else(|| word.stored_single_field_parameter(session))?
        .trim_matches([' ', '\t', '\n', '\r']);
    crate::Session::plain_decimal(raw).or_else(|| {
        crate::word::is_identifier(raw)
            .then(|| session.referenced_scalar(raw))
            .flatten()
            .and_then(crate::Session::plain_decimal)
    })
}

// Only a present element can bypass the different unset rules for slices and lengths.
fn simple_indexed_value<'s>(session: &'s Session, name: &str) -> Option<&'s str> {
    let (base, sub) = crate::session::array::subscript(name)?;
    if !crate::word::is_identifier(base) {
        return None;
    }
    let index = crate::arithmetic::simple_index(session, sub)?;
    session.stored_indexed_element(base, index)?
}

fn resolve_simple_rhs<'s>(
    session: &'s Session,
    word: &'s Word,
    key_buf: &mut [u8; 128],
    destination: Option<&str>,
) -> Option<&'s str> {
    if let Some(v) = word.as_literal() {
        return Some(v);
    }
    if let Some(v) = word.stored_parameter(session) {
        return Some(v);
    }
    let Word::Expanded(parts) = word else {
        return None;
    };
    use crate::word::Part;
    let parts = match parts.as_slice() {
        [Part::Text(empty), rest @ ..] if empty.is_empty() => rest,
        other => other,
    };
    match parts {
        [Part::Parameter { name, .. } | Part::BraceParameter(name)] => {
            let (base, sub) = crate::session::array::subscript(name)?;
            if sub.is_empty() || matches!(sub, "@" | "*") || !crate::word::is_identifier(base) {
                return None;
            }
            if let Some(map) = session.stored_assoc(base) {
                let key = expand_simple_key(session, sub, key_buf, false)?;
                return match map.get(key) {
                    Some(v) => Some(v),
                    None if !session.nounset => Some(""),
                    None => None,
                };
            }
            let index = crate::arithmetic::simple_index(session, sub)?;
            match session.stored_indexed_element(base, index)? {
                Some(v) => Some(v),
                None if !session.nounset => Some(""),
                None => None,
            }
        }
        [Part::Trim(trim)] if crate::word::is_identifier(&trim.name) => {
            let mut pat_buf = [0u8; 64];
            let needle = simple_trim_needle(&trim.pattern, trim.prefix, &mut pat_buf)?;
            let src = session.referenced_scalar(&trim.name)?;
            match needle {
                SimpleTrim::Exact(lit) => Some(if trim.prefix {
                    src.strip_prefix(lit).unwrap_or(src)
                } else {
                    src.strip_suffix(lit).unwrap_or(src)
                }),
                SimpleTrim::Wildcard("") => Some(if trim.longest { "" } else { src }),
                SimpleTrim::Wildcard(needle) if trim.prefix => {
                    let pos = if trim.longest {
                        src.rfind(needle)
                    } else {
                        src.find(needle)
                    };
                    Some(pos.map_or(src, |i| &src[i + needle.len()..]))
                }
                SimpleTrim::Wildcard(needle) => {
                    let pos = if trim.longest {
                        src.find(needle)
                    } else {
                        src.rfind(needle)
                    };
                    Some(pos.map_or(src, |i| &src[..i]))
                }
            }
        }
        [Part::Alternative(alt)]
            if crate::word::is_identifier(&alt.name)
                && matches!(
                    alt.op,
                    crate::word::Alternative::Default | crate::word::Alternative::Alternate
                ) =>
        {
            let present = session.stored_or_unset_scalar(&alt.name)?;
            let is_set = match present {
                Some(v) => !alt.check_empty || !v.is_empty(),
                None => false,
            };
            match alt.op {
                crate::word::Alternative::Default if is_set => present,
                crate::word::Alternative::Alternate if !is_set => Some(""),
                _ => plain_word_text(&alt.word).or_else(|| alt.word.stored_parameter(session)),
            }
        }
        [Part::Modify(modify)] => {
            if let crate::word::Modification::Slice { offset, length } = &modify.operation {
                let off = plain_slice_bound(session, offset)?;
                let len = match length {
                    Some(len_w) => Some(plain_slice_bound(session, len_w)?),
                    None => None,
                };
                if crate::word::is_identifier(&modify.name) {
                    let src = session.referenced_scalar(&modify.name)?;
                    return crate::word::stored_slice(src, off, len, || {
                        session.stored_char_count(&modify.name, true)
                    })
                    .ok();
                }
                let src = session
                    .positional_value(&modify.name)
                    .or_else(|| simple_indexed_value(session, &modify.name))?;
                // An ineligible write retries expansion. Avoid scanning a
                // long source twice. Prepared arguments have no destination.
                if src.len() >= 256
                    && !matches!((off, len), (-128..=128, Some(0..=128)))
                    && destination.is_some_and(|key| !session.can_append_scalar(key))
                {
                    return None;
                }
                return crate::word::stored_slice(src, off, len, || {
                    session.positional_slice_count(&modify.name)
                })
                .ok();
            }
            None
        }
        _ => None,
    }
}

fn assign_existing_word(session: &mut Session, key: &str, word: &Word) -> bool {
    if !key.ends_with('+')
        && let Some((base, sub)) = crate::session::array::subscript(key)
        && !sub.is_empty()
    {
        let mut lhs_buf = [0u8; 128];
        let mut rhs_key_buf = [0u8; 128];
        if session.stored_assoc(base).is_some()
            && let Some(assoc_key) = expand_simple_key(session, sub, &mut lhs_buf, true)
            && let Some(value) = resolve_simple_rhs(session, word, &mut rhs_key_buf, Some(key))
        {
            let mut val_buf = [0u8; 128];
            if value.len() <= val_buf.len() {
                let len = value.len();
                val_buf[..len].copy_from_slice(value.as_bytes());
                return session.assign_existing_assoc(
                    base,
                    assoc_key,
                    std::str::from_utf8(&val_buf[..len]).unwrap(),
                );
            }
            let owned = value.to_owned();
            return session.assign_existing_assoc(base, assoc_key, &owned);
        }
        let index = crate::arithmetic::simple_index(session, sub);
        if let Some(index) = index
            && index >= 0
            && let Some(value) = resolve_simple_rhs(session, word, &mut rhs_key_buf, Some(key))
        {
            let mut bytes = [0; 128];
            let staged = if value.len() <= bytes.len() {
                let len = value.len();
                bytes[..len].copy_from_slice(value.as_bytes());
                std::borrow::Cow::Borrowed(std::str::from_utf8(&bytes[..len]).unwrap())
            } else {
                std::borrow::Cow::Owned(value.to_owned())
            };
            return session.assign_existing_indexed(base, index, staged);
        }
        return false;
    }
    if let Some(value) = word.as_literal() {
        return session.assign_existing_literal(key, value);
    }
    if let Word::Expanded(parts) = word {
        use crate::word::Part;
        let parts = match parts.as_slice() {
            [Part::Text(empty), rest @ ..] if empty.is_empty() => rest,
            other => other,
        };
        match parts {
            [Part::Arithmetic { expression, .. }] => {
                if let Some(Ok(n)) = expression.compiled(session, false) {
                    return session.assign_existing_number(key, n);
                }
            }
            [Part::Parameter { name, .. } | Part::BraceParameter(name)]
                if let Some((base, is_at, false)) = crate::word::array_elements_name(name)
                    && session.assign_existing_joined_array(key, base, is_at) =>
            {
                return true;
            }
            [Part::Parameter { name, .. } | Part::BraceParameter(name)]
                if name.starts_with('#') =>
            {
                let name = &name[1..];
                if let Some(n) = session.stored_char_count(name, true).or_else(|| {
                    let value = simple_indexed_value(session, name)?;
                    (value.len() < 256 || session.can_append_scalar(key))
                        .then(|| crate::word::character_count(value))
                }) {
                    return session.assign_existing_number(key, n as i64);
                }
            }
            [
                Part::Parameter { name, .. } | Part::BraceParameter(name),
                Part::Text(suffix) | Part::Pattern(suffix),
            ] if name == key && session.can_append_scalar(key) => {
                return session.append_plain_scalar(key, suffix);
            }
            [Part::Parameter { name, .. } | Part::BraceParameter(name)]
                if session.copy_existing_scalar(key, name) =>
            {
                return true;
            }
            [Part::Modify(modify)]
                if !key.ends_with('+') && crate::word::is_identifier(&modify.name) =>
            {
                match &modify.operation {
                    crate::word::Modification::Case {
                        direction,
                        all,
                        pattern,
                    } if plain_word_text(pattern) == Some("") => {
                        if session.assign_existing_case(key, &modify.name, *direction, *all) {
                            return true;
                        }
                    }
                    crate::word::Modification::Replace {
                        pattern,
                        replacement,
                        mode,
                    } if !session.shopt.nocasematch => {
                        let mut pat_buf = [0u8; 64];
                        if let Some(SimpleTrim::Exact(needle)) =
                            simple_trim_needle(pattern, true, &mut pat_buf)
                            && !needle.is_empty()
                            && let Some(rep) = plain_word_text(replacement)
                            && !rep.contains(['&', '\\'])
                            && session.assign_existing_replace(
                                key,
                                &modify.name,
                                needle,
                                rep,
                                *mode,
                            )
                        {
                            return true;
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    let mut rhs_key_buf = [0u8; 128];
    let Some(value) = resolve_simple_rhs(session, word, &mut rhs_key_buf, Some(key)) else {
        return false;
    };
    // Aliasing assignments can still stage a short RHS across mutable lookup.
    let mut bytes = [0; 128];
    if value.len() <= bytes.len() {
        let len = value.len();
        bytes[..len].copy_from_slice(value.as_bytes());
        return session.assign_existing_literal(key, std::str::from_utf8(&bytes[..len]).unwrap());
    }
    let value = value.to_owned();
    session.assign_existing_text(key, value.into())
}

pub(crate) fn run_simple_words(
    words: &[Word],
    last_status: u8,
    replace: bool,
    session: &mut Session,
) -> io::Result<Flow> {
    session.with_substitution_path(true, |session| {
        if let Some(flow) = crate::traps::debug(session, last_status) {
            return Ok(flow);
        }
        if !session.xtrace
            && !session.keyword
            && !session.traps.observes_commands()
            && let [first, arg] = words
            && first.as_literal() == Some(":")
            && !session.disabled_builtins.contains(":")
            && (!session.functions.contains_key(":") || session.posix)
            && let Word::Expanded(parts) = arg
            && let [crate::word::Part::Arithmetic { expression, quoted }] = parts.as_slice()
            && let Some(n) = expression.colon_argument(session, *quoted)
        {
            crate::session::copy_text(
                session.last_argument.get_or_insert_with(String::new),
                itoa::Buffer::new().format(n),
            );
            return Ok(Flow::Continue(0));
        }
        if session.keyword || (session.jobs.controlling() && session.current_command.is_none()) {
            let cmd = SimpleCommand {
                words: words.to_vec(),
                ..Default::default()
            };
            return foreground(std::borrow::Cow::Owned(cmd), last_status, replace, session);
        }
        let name = if session.jobs.controlling() {
            session
                .current_command
                .as_ref()
                .map(|loc| loc.text().to_owned())
        } else {
            None
        };
        let cmd = match prepare::borrowed_arguments(words, session, last_status) {
            Ok(cmd) => cmd,
            Err(e) => {
                e.report("");
                return Ok(e.flow(session));
            }
        };
        run_prepared(cmd, name, last_status, replace, session)
    })
}

pub(crate) fn run_single(
    raw: std::borrow::Cow<'_, SimpleCommand<Word>>,
    last_status: u8,
    replace: bool,
    session: &mut Session,
) -> io::Result<Flow> {
    let simple = raw.compound.is_none();
    session.with_substitution_path(simple, |session| {
        if simple && let Some(flow) = crate::traps::debug(session, last_status) {
            return Ok(flow);
        }
        foreground(raw, last_status, replace, session)
    })
}

// A lastpipe tail runs in this shell and can install a CHLD trap before
// the other stages are reaped. Only skip children for simple consumers
// that cannot run shell code or change the trap.
fn simple_consumer(tail: &SimpleCommand<Word>, session: &Session) -> bool {
    let Some(name @ ("read" | "true" | "false" | ":")) =
        tail.words.first().and_then(Word::as_literal)
    else {
        return false;
    };
    if tail.compound.is_some()
        || !tail.redirects.is_empty()
        || session.xtrace
        || session.functions.contains_key(name)
        || session.disabled_builtins.contains(name)
        || !tail.assignments.is_empty()
            && !matches!(&*tail.assignments, [(key, Assignment::Scalar(Word::Literal(value)))]
                if key == "IFS" && value.is_empty() && !session.is_nameref(key) && !session.integer(key))
    {
        return false;
    }
    let mut args = &tail.words[1..];
    if name != "read" {
        return args.iter().all(|word| word.as_literal().is_some());
    }
    // Even a quoted literal subscript can run commands when read assigns it.
    // Only recognize plain targets and literal byte/character counts here.
    if args.first().and_then(Word::as_literal) == Some("-r") {
        args = &args[1..];
    }
    if let [flag, count, rest @ ..] = args
        && matches!(flag.as_literal(), Some("-N" | "-n"))
        && count
            .as_literal()
            .is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit()))
    {
        args = rest;
    }
    if args.is_empty() {
        session.plain_read_target("REPLY")
    } else {
        args.iter().all(|word| {
            word.as_literal()
                .is_some_and(|name| session.plain_read_target(name))
        })
    }
}

pub fn run_pipeline(
    pipeline: Pipeline<Word>,
    last_status: u8,
    replace: bool,
    session: &mut Session,
    background: bool,
) -> io::Result<Flow> {
    let mut pipeline = pipeline.into_vec();
    let pipefail = session.pipefail;
    if pipeline.len() == 1 && !background {
        return run_single(
            std::borrow::Cow::Owned(pipeline.pop().unwrap()),
            last_status,
            replace,
            session,
        );
    }
    let _interrupt = crate::traps::ForegroundInterrupt::new(session, !background);
    // Only an unquoted percent at the start of the original command word can
    // resume an existing job in the parent for an asynchronous command.
    if background
        && let [stage] = pipeline.as_slice()
        && stage
            .location
            .as_ref()
            .is_some_and(|loc| loc.text().starts_with('%'))
    {
        return session.with_substitution_path(true, |session| {
            if let Some(flow) = crate::traps::debug(session, last_status) {
                return Ok(flow);
            }
            let raw = pipeline.pop().unwrap();
            match prepare(raw, session, last_status, CommandContext::BackgroundJobSpec) {
                Ok(cmd) => run_prepared(cmd, None, last_status, false, session),
                Err(error) => {
                    error.report("");
                    Ok(error.flow(session))
                }
            }
        });
    }
    let mut launch = session.jobs.launch(background, pipeline.len() == 1);
    let managed = background || launch.group.is_some();
    let name = job_label(&pipeline, background, session);
    let stage_names = if managed && pipeline.len() > 1 {
        pipeline
            .iter()
            .map(|cmd| {
                let source = cmd.location.as_ref().map_or("command", |loc| loc.text());
                if cmd.pipe_stderr {
                    format!("{source} 2>&1").into_boxed_str()
                } else {
                    source.into()
                }
            })
            .collect()
    } else {
        Box::default()
    };
    let mut input =
        if background && launch.group.is_none() && (session.posix || !session.stdin_redirected) {
            Some(private_fd(std::fs::File::open("/dev/null")?.into())?)
        } else {
            None
        };
    let length = pipeline.len();
    let keep_pid = !managed
        && session.shopt.lastpipe
        && pipeline
            .last()
            .is_some_and(|tail| !simple_consumer(tail, session));
    let mut stages: Vec<Stage> = Vec::with_capacity(length);
    let mut last_flow = None;
    for (i, mut raw) in pipeline.into_iter().enumerate() {
        let _action_aliases = if session.traps.in_action() {
            raw.location
                .as_deref()
                .map(crate::parser::Location::enter_trap_statement)
        } else {
            if let Some(loc) = raw.location.take() {
                session.current_command = Some(*loc);
            }
            None
        };
        let simple = raw.compound.is_none();
        let path = if simple {
            session.pending_path.take()
        } else {
            None
        };
        if simple && let Some(flow) = crate::traps::debug(session, last_status) {
            session.finish_substitution_path(path);
            drop(input);
            session.jobs.restore();
            session
                .jobs
                .detach_started(stages.iter().filter_map(|stage| stage.pid()));
            return Ok(flow);
        }
        let stage = (|| {
            let incoming = input.take();
            if i + 1 == length
                && !managed
                && session.shopt.lastpipe
                && let Some(reader) = incoming
            {
                let flow = lastpipe(raw, reader, last_status, session)?;
                let code = match flow {
                    Flow::Continue(code) | Flow::CompoundRedirect(code) => {
                        return Ok(Stage::Status(code));
                    }
                    Flow::Exit(code)
                    | Flow::NextInput(code)
                    | Flow::Discard(code)
                    | Flow::Unwind(code)
                    | Flow::Return(code) => code,
                    Flow::Break(..) | Flow::LoopContinue(_) => 0,
                };
                last_flow = Some(flow);
                return Ok(Stage::Status(code));
            }
            let output = if i + 1 < length {
                let (reader, writer) = pipe()?;
                input = Some(reader);
                Some(writer)
            } else {
                None
            };
            start_raw(
                raw,
                StagePipes {
                    input: incoming,
                    output,
                    next_reader: input.as_ref(),
                    live_writer: stages.last().is_some_and(|stage| stage.pid().is_some()),
                    keep_pid,
                },
                last_status,
                session,
                launch,
            )
        })();
        session.finish_substitution_path(path);
        match stage {
            Ok(stage) => {
                stage.join_group(&mut launch);
                stages.push(stage);
            }
            Err(e) => {
                drop(input);
                session
                    .jobs
                    .detach_started(stages.iter().filter_map(|stage| stage.pid()));
                session.jobs.restore();
                return Err(e);
            }
        }
    }
    if managed {
        let processes = stages
            .into_iter()
            .map(|s| match s {
                Stage::Child(p) | Stage::GroupedChild(p) => Ok(p),
                Stage::Status(c) => Err(c),
            })
            .collect();
        launch.quiet = session.source_depth > 0 || session.traps.in_action();
        let (code, pid) = session.jobs.finish(
            launch,
            processes,
            name.unwrap_or_default(),
            stage_names,
            pipefail,
            &mut session.pipe_status,
        )?;
        if background {
            session.last_background = pid;
        }
        return Ok(Flow::Continue(code));
    }
    let mut status = 0;
    let mut wait_error = None;
    session.pipe_status.clear();
    let last_stage = stages.len().checked_sub(1);
    for (index, stage) in stages.into_iter().enumerate() {
        let result = match stage {
            Stage::Child(pid) | Stage::GroupedChild(pid)
                if Some(index) == last_stage && last_flow.is_none() =>
            {
                wait_foreground(pid, session)
            }
            Stage::Child(pid) | Stage::GroupedChild(pid) => {
                wait_with_session(pid, session, false).map(|(code, _)| code)
            }
            Stage::Status(code) => Ok(code),
        };
        session.pipe_status.push(*result.as_ref().unwrap_or(&1));
        match result {
            Ok(code) if !pipefail || code != 0 => status = code,
            Ok(_) => {}
            Err(error) => wait_error = Some(error),
        }
    }
    if let Some(e) = wait_error {
        return Err(e);
    }
    Ok(last_flow.unwrap_or(Flow::Continue(status)))
}
