mod helper;
mod integer;

use std::io::{self, Read};
use std::os::fd::{AsFd, AsRawFd, IntoRawFd};

use crate::{Flow, Session, execute_program, parser};

// A zero size on a virtual filesystem can describe a live stream. Keep its
// open and read in the child. Unknown filesystems take the same path.
fn regular_storage(query: impl FnOnce(&mut libc::statfs) -> libc::c_int) -> bool {
    let mut info = unsafe { std::mem::zeroed() };
    if query(&mut info) != 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    return matches!(
        info.f_type as _,
        libc::EXT4_SUPER_MAGIC
            | libc::XFS_SUPER_MAGIC
            | libc::BTRFS_SUPER_MAGIC
            | libc::TMPFS_MAGIC
            | libc::OVERLAYFS_SUPER_MAGIC
            | libc::F2FS_SUPER_MAGIC
    );
    #[cfg(target_os = "macos")]
    {
        let name = info.f_fstypename.map(|c| c as u8);
        name.starts_with(b"apfs\0") || name.starts_with(b"hfs\0")
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    false
}

fn read_regular_file(file: &std::fs::File, size: u64, output: &mut Vec<u8>) -> io::Result<()> {
    // One extra byte distinguishes EOF from a stale size without growing a full buffer.
    const MAX_INITIAL_SIZE: usize = 64 * 1024 * 1024;
    output.try_reserve_exact(size.min(MAX_INITIAL_SIZE as u64) as usize + 1)?;
    loop {
        output.try_reserve(1)?;
        if crate::input::read_spare(file, output, MAX_INITIAL_SIZE + 1)? == 0 {
            return Ok(());
        }
    }
}

fn capture_arguments(
    words: &[parser::Word],
    session: &mut Session,
    last: u8,
) -> Option<Vec<String>> {
    if !words.iter().all(|w| {
        w.as_literal().is_some() || !session.nounset && (inert_operand(w, session, false) ||
            matches!(w, parser::Word::Expanded(parts) if matches!(parts.as_slice(),
                [crate::word::Part::Parameter {name, quoted: true}]
                if name.strip_suffix("[@]").is_some_and(|base| inert_parameter(base, session) && session.stored_array(base)))))
    }) {
        return None;
    }
    let captured = std::cell::Cell::new(None);
    let mut env = crate::expansion::Expansion::new(session, last, &captured);
    let mut args = Vec::with_capacity(words.len());
    for word in words {
        if let Some(text) = word.as_literal() {
            args.push(text.into());
        } else {
            env.append_fields(word.clone(), &mut args).ok()?;
        }
    }
    Some(args)
}

// The shell resolves a leading % as a job specification before invoking
// a function, even if a function with exactly that name exists.
fn capture_function<'a>(session: &'a Session, name: &str) -> Option<&'a crate::session::Function> {
    if name.starts_with('%') {
        return None;
    }
    session.functions.get(name)
}

// A literal output helper cannot observe a missing function frame. Its call
// still determines $_, even if the helper takes no arguments.
fn current_output<'a>(
    session: &mut Session,
    call: SimpleRef<'a>,
    last: u8,
) -> Option<(Vec<String>, Option<&'a str>)> {
    let name = call.words().first()?.as_literal()?;
    let Some(function) = capture_function(session, name) else {
        if !session.disabled_builtins.contains(name)
            && (name == "echo"
                || name == "printf"
                    && crate::session::printf::read_only_format(call.words().get(1)?.as_literal()?))
        {
            return Some((capture_arguments(call.words(), session, last)?, None));
        }
        return None;
    };
    if session.posix && (crate::execute::special_builtin(name) || name.contains('/'))
        || session.shopt.extdebug
        || session.traced_functions.contains(name)
        || session.is_nameref("FUNCNEST")
        || session.function_nesting_full()
        || !call.words().iter().all(|w| w.as_literal().is_some())
    {
        return None;
    }
    let cmd = sole_plain_command(function.definition.body.statements())?;
    let words = cmd.words();
    let program = words.first()?.as_literal()?;
    if session.keyword && cmd.has_keyword_args()
        || session.functions.contains_key(program)
        || session.disabled_builtins.contains(program)
        || !(program == "echo"
            || program == "printf"
                && matches!(words.get(1)?.as_literal()?, "%s" | "%s\n" | "%s\\n"))
    {
        return None;
    }
    let args = words
        .iter()
        .map(|w| w.as_literal().map(str::to_owned))
        .collect::<Option<_>>()?;
    Some((args, call.words().last()?.as_literal()))
}

pub(crate) fn current_substitution(
    session: &mut Session,
    body: &[parser::Statement],
    last: u8,
    reply: bool,
) -> Result<(String, u8), crate::expansion::Error> {
    if body.is_empty() {
        return Ok((String::new(), 0));
    }
    // A tested command substitution propagates its ignore-return flag.
    // Tested eval/source also suppress inherited errexit and ERR.
    let inherit_test =
        session.substitution_shell || session.tested_eval && session.shopt.inherit_errexit;
    // The inherited condition controls failure propagation, not how
    // a single read-only command writes its output.
    let ignore_failure = inherit_test && session.tested_depth > 0;
    if !reply
        // Failed argument expansion falls back to the evaluator. A second
        // lookup of indirect IFS could observe or change different state.
        && !session.is_nameref("IFS")
        && !session.noexec
        && !session.xtrace
        && !session.traps.observes_commands()
        && let Some(cmd) = sole_plain_command(body)
        && (!session.keyword || !cmd.has_keyword_args())
        && let Some((words, arg)) = current_output(session, cmd, last)
    {
        let mut output = Vec::new();
        let code = if words[0] == "echo" {
            crate::builtins::echo_into(&words[1..], &mut output, session);
            0
        } else {
            crate::session::printf::run(session, &words[1..], Some(&mut output))
        };
        session.remember_argument(arg.unwrap_or_else(|| words.last().unwrap()));
        if code != 0 && !ignore_failure && session.shopt.inherit_errexit && session.exit_on_error()
        {
            return Err(crate::expansion::Error::control(Flow::Exit(code)));
        }
        return Ok(captured_output(output, code)?);
    }
    let callsite = session.current_command.clone();
    let pipeline = session.pipe_status.clone();
    let restore_errexit =
        (!session.shopt.inherit_errexit).then(|| std::mem::take(&mut session.errexit));
    let verbose = std::mem::take(&mut session.verbose);
    let tested = (!inherit_test).then(|| std::mem::take(&mut session.tested_depth));
    session.enter_function(&mut Default::default());
    session.substitution_scopes += 1;
    if reply {
        session.local_reply(last);
    }
    let directory = (!reply)
        .then(|| crate::temp::preferred(session).map(|s| s.into_owned()))
        .flatten();
    let mut run = || crate::eval::borrowed_program(session, body, last, false);
    let captured = if reply {
        let flow = run();
        Ok((flow, Vec::new()))
    } else {
        crate::execute::capture_stdout(directory.as_deref(), run)
    };
    let value = reply.then(|| session.get("REPLY").unwrap_or_default());
    session.substitution_scopes -= 1;
    session.leave_function();
    session.verbose = verbose;
    if let Some(saved) = tested {
        session.tested_depth = saved;
    }
    if let Some(saved) = restore_errexit {
        session.errexit = saved;
    }
    session.pipe_status = pipeline;
    session.current_command = callsite;
    let (flow, output) = captured.map_err(|_| "cannot capture current-shell output")?;
    // The body is its own input unit: an expansion error ends it, not the
    // command that contains the substitution. A forked shell still exits.
    let flow = if session.subshell_depth == 0 {
        flow.finish_input_unit()
    } else {
        flow
    };
    let status = match flow {
        Flow::Continue(n) | Flow::Return(n) => n,
        other => return Err(crate::expansion::Error::control(other)),
    };
    match value {
        Some(value) => Ok((value, status)),
        None => Ok(captured_output(output, status)?),
    }
}

pub fn capture_substitution(
    session: &mut Session,
    body: &[parser::Statement],
    last: u8,
) -> Result<(String, u8), &'static str> {
    capture_input(session, body, last, None, None)
}

pub(crate) fn capture_input(
    session: &mut Session,
    body: &[parser::Statement],
    last: u8,
    script: Option<(&str, usize)>,
    site_line: Option<usize>,
) -> Result<(String, u8), &'static str> {
    #[cfg(target_os = "linux")]
    let mut child_input = None;
    let single = sole_command(body);
    let input = single.and_then(|s| match s {
        SimpleRef::Command(cmd) => input_only(cmd),
        SimpleRef::Words(_) => None,
    });
    // A literal read of an ordinary file has no substitutions to isolate.
    // Keep streams, virtual files, error reporting and trap execution in the child.
    let metadata = input
        .and_then(|word| stored_path(word, session, session.posix && !session.interactive))
        .map(|path| (path, std::fs::metadata(path)));
    if let Some((path, Ok(ref before))) = metadata
        && before.is_file()
    {
        use std::os::unix::fs::OpenOptionsExt;
        if before.len() == 0
            && !std::ffi::CString::new(path)
                .is_ok_and(|p| regular_storage(|info| unsafe { libc::statfs(p.as_ptr(), info) }))
        {
            // Resolve process-relative names such as /proc/self/stat in the
            // caller. O_PATH pins the object without opening a stream for I/O.
            #[cfg(target_os = "linux")]
            if let Ok(file) = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_PATH)
                .open(path)
            {
                child_input = crate::execute::private_fd(file.into()).ok();
            }
        } else if let Ok(file) = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
            && let Ok(metadata) = file.metadata()
            && metadata.is_file()
            && (metadata.len() > 0
                || regular_storage(|info| unsafe { libc::fstatfs(file.as_raw_fd(), info) }))
        {
            let mut output = Vec::new();
            if let Err(e) = read_regular_file(&file, metadata.len(), &mut output) {
                diagnostic!("{e}");
                return captured_output(output, 1);
            }
            return captured_output(output, 0);
        }
    }
    if let Some((path, Err(e))) = metadata
        && matches!(
            e.kind(),
            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
        )
    {
        diagnostic!("{path}: {}", crate::builtins::os_message(&e));
        return captured_output(Vec::new(), 1);
    }
    if script.is_none()
        && let Some(result) = capture_simple(session, body, single, last, site_line)
    {
        return result;
    }
    session.jobs.poll_changes(&mut session.traps);
    let (read, write) = std::io::pipe().map_err(|_| "cannot open command substitution pipe")?;
    let prepared = match single {
        Some(SimpleRef::Command(cmd)) if script.is_none() && !cmd.redirects.is_empty() => {
            crate::execute::prepare_here_capture(cmd, session, last)
        }
        _ => None,
    };
    let pid = session
        .fork_shell()
        .map_err(|_| "cannot fork command substitution")?;
    if pid == 0 {
        drop(read);
        if write.as_raw_fd() == 1 {
            let fd = write.into_raw_fd();
            if unsafe { libc::fcntl(fd, libc::F_SETFD, 0) } < 0 {
                unsafe { libc::_exit(1) }
            }
        } else {
            if unsafe { libc::dup2(write.as_raw_fd(), 1) } < 0 {
                unsafe { libc::_exit(1) }
            }
            drop(write);
        }
        // fork already isolated the complete session, including shell variables.
        session.enter_subshell();
        session.substitution_shell = true;
        session.discard_status.get_or_insert(1);
        crate::traps::shell_quit_mode(true);
        session.jobs.quiet = true;
        session.trace_depth += 1;
        session.verbose = false;
        session.jobs.forked(true);
        session.interactive = false;
        session.command_string = false;
        session.errexit &= session.shopt.inherit_errexit;
        if let Some(path) = input {
            let code = (|| {
                let captured = std::cell::Cell::new(None);
                let filename = crate::expansion::Expansion::new(session, last, &captured)
                    .redirect_path(path.clone())
                    .map_err(std::io::Error::other)?;
                #[cfg(target_os = "linux")]
                let file = match &child_input {
                    Some(fd) => std::fs::File::open(format!("/proc/self/fd/{}", fd.as_raw_fd()))
                        .or_else(|_| std::fs::File::open(&filename)),
                    None => std::fs::File::open(&filename),
                };
                #[cfg(not(target_os = "linux"))]
                let file = std::fs::File::open(&filename);
                let mut file = file.map_err(|e| {
                    io::Error::new(
                        e.kind(),
                        format!("{filename}: {}", crate::builtins::os_message(&e)),
                    )
                })?;
                // Write straight to fd 1. Stdout's line buffer could retain the
                // last bytes across _exit when the file has no final newline.
                let mut stdout =
                    std::fs::File::from(std::io::stdout().as_fd().try_clone_to_owned()?);
                std::io::copy(&mut file, &mut stdout)?;
                Ok::<_, std::io::Error>(())
            })();
            if let Err(e) = &code {
                diagnostic!("{e}");
            }
            unsafe { libc::_exit(i32::from(code.is_err())) }
        }
        if let Some(plan) = &prepared
            && let Some(code) = plan.launch(session)
        {
            crate::subshell::exit_child(session, code);
        }
        drop(prepared);
        let flow = match script {
            Some((source, line)) => crate::input::backquote_text(session, source, last, line),
            None if let Some(line) = site_line => {
                // The child runs the ordinary evaluator with its physical call
                // site. Parent-side builtin capture can borrow the shared words.
                let mut statement = body[0].clone();
                statement.location.set_line(line);
                crate::eval::borrowed_program(session, std::slice::from_ref(&statement), last, true)
            }
            None => crate::eval::borrowed_program(session, body, last, true),
        };
        let code = flow.child_status();
        crate::subshell::exit_child(session, code)
    }
    // A writer can fill the pipe before it exits. Drain first, then reap even
    // when reading fails. The parent must drop its own writer to observe EOF.
    drop(prepared);
    drop(write);
    read_output(read, pid, session, true)
}

// Stop reading when a signal ends the shell. The producer may never finish.
struct Capture<R>(R);

fn capture_ending() -> io::Result<()> {
    match crate::traps::ending_signal() {
        Some(_) => Err(io::Error::other("shell is ending")),
        None => Ok(()),
    }
}

impl<R: Read> Read for Capture<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        capture_ending()?;
        self.0.read(buffer).or_else(|e| {
            capture_ending()?;
            Err(e)
        })
    }
}

impl<R: AsRawFd> AsRawFd for Capture<R> {
    fn as_raw_fd(&self) -> std::os::fd::RawFd {
        self.0.as_raw_fd()
    }
}

// Keep the standard short-read path for ordinary substitutions. A producer
// that fills the first page can feed larger reads directly into spare capacity.
#[cfg(not(target_os = "macos"))]
fn drain_capture(
    read: &mut impl Read,
    output: &mut Vec<u8>,
    nuls: &mut DroppedNuls,
) -> io::Result<()> {
    // A capture below the squeeze interval keeps the single growing read.
    while read
        .by_ref()
        .take(SQUEEZE_INTERVAL as u64)
        .read_to_end(output)?
        == SQUEEZE_INTERVAL
    {
        nuls.squeeze(output);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn drain_capture(
    read: &mut (impl Read + AsRawFd),
    output: &mut Vec<u8>,
    nuls: &mut DroppedNuls,
) -> io::Result<()> {
    let first = read.take(8192).read_to_end(output)?;
    if first == 8192 {
        loop {
            if (1024 * 1024..2 * 1024 * 1024).contains(&output.capacity())
                && output.capacity() - output.len() < 64 * 1024
            {
                // An anonymous mapping commits only the pages read from the pipe.
                let _ = output.try_reserve_exact(16 * 1024 * 1024 - output.len());
            }
            output.try_reserve(64 * 1024)?;
            capture_ending()?;
            if crate::input::read_spare(read, output, 1024 * 1024)? == 0 {
                break;
            }
            nuls.squeeze(output);
        }
    }
    Ok(())
}

pub(super) fn read_output(
    read: impl Read + std::os::fd::AsRawFd,
    pid: libc::pid_t,
    session: &mut Session,
    substitution_process: bool,
) -> Result<(String, u8), &'static str> {
    let mut read = Capture(read);
    let mut output = Vec::new();
    let mut nuls = DroppedNuls::default();
    let result = if crate::editor::preview::can_wait() {
        crate::editor::preview::read_capture(&mut read, &mut output, |out| nuls.squeeze(out))
            .and_then(|eof| match eof {
                true => Ok(()),
                false => drain_capture(&mut read, &mut output, &mut nuls),
            })
    } else if session.has_pending_children() {
        (|| {
            let mut buffer = [0; 8192];
            while session.has_pending_children() {
                match session.wait_for_input(read.as_raw_fd(), None, false) {
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                        capture_ending()?;
                        continue;
                    }
                    result => {
                        result?;
                    }
                }
                match read.read(&mut buffer) {
                    Ok(0) => return Ok(()),
                    Ok(n) => {
                        output.extend_from_slice(&buffer[..n]);
                        nuls.squeeze(&mut output);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(e),
                }
            }
            drain_capture(&mut read, &mut output, &mut nuls)
        })()
    } else {
        drain_capture(&mut read, &mut output, &mut nuls)
    };
    drop(read);
    if result.is_err()
        && let Some(signal) = crate::traps::ending_signal()
    {
        return Ok((String::new(), crate::traps::signal_status(signal)));
    }
    let (code, signal) = crate::execute::wait_with_session(pid, session, false)
        .map_err(|_| "cannot wait for command substitution")?;
    if session.interactive
        && !session.jobs.controlling()
        && crate::INTERRUPTED.load(std::sync::atomic::Ordering::Relaxed)
    {
        session.jobs.foreground_interrupted = true;
    }
    if substitution_process && signal == Some(libc::SIGINT) && !session.posix {
        // A substitution killed by SIGINT interrupts its caller too. An
        // ordinary exit 130 has the same numeric status but leaves it running.
        unsafe { crate::sys::raise(libc::SIGINT) };
    }
    result.map_err(|_| "cannot read command substitution")?;
    finish_capture(output, code, nuls.found)
}

const SQUEEZE_INTERVAL: usize = 1024 * 1024;

// NUL bytes never reach the value. Drop them as a large capture arrives, so
// that a stream of them cannot grow the buffer without a bound.
#[derive(Default)]
struct DroppedNuls {
    scanned: usize,
    found: bool,
}

impl DroppedNuls {
    fn squeeze(&mut self, output: &mut Vec<u8>) {
        if output.len() - self.scanned < SQUEEZE_INTERVAL {
            return;
        }
        if let Some(first) = memchr::memchr(0, &output[self.scanned..]) {
            let mut kept = self.scanned + first;
            for at in kept + 1..output.len() {
                if output[at] != 0 {
                    output[kept] = output[at];
                    kept += 1;
                }
            }
            output.truncate(kept);
            self.found = true;
        }
        self.scanned = output.len();
    }
}

fn captured_output(output: Vec<u8>, code: u8) -> Result<(String, u8), &'static str> {
    finish_capture(output, code, false)
}

fn finish_capture(
    mut output: Vec<u8>,
    code: u8,
    dropped_nul: bool,
) -> Result<(String, u8), &'static str> {
    // On static musl the standard slice search wins for large pipe captures.
    #[cfg(target_os = "macos")]
    let contains_nul = memchr::memchr(0, &output).is_some();
    #[cfg(not(target_os = "macos"))]
    let contains_nul = output.contains(&0);
    if contains_nul || dropped_nul {
        diagnostic!("warning: command substitution: ignored null byte in input");
    }
    if contains_nul {
        output.retain(|&b| b != 0);
    }
    while output.last() == Some(&b'\n') {
        output.pop();
    }
    // An assigned capture can outlive the command. Release large reservations
    // when a short read, discarded NULs or trailing newlines left little text.
    if output.capacity() > 8192 && output.len() < output.capacity() / 4 {
        output.shrink_to_fit();
    }
    let value =
        String::from_utf8(output).map_err(|_| "command substitution produced invalid UTF-8")?;
    Ok((value, code))
}

#[derive(Clone, Copy)]
enum SimpleRef<'a> {
    Words(&'a [parser::Word]),
    Command(&'a parser::SimpleCommand<parser::Word>),
}

impl<'a> SimpleRef<'a> {
    fn from_statement(statement: &'a parser::Statement) -> Option<Self> {
        match &statement.command {
            parser::Command::Simple(words) => Some(Self::Words(words)),
            _ => statement.single_stage().map(Self::Command),
        }
    }

    fn words(self) -> &'a [parser::Word] {
        match self {
            Self::Words(words) => words,
            Self::Command(cmd) => &cmd.words,
        }
    }

    fn redirects(self) -> &'a [parser::Redirect<parser::Word>] {
        match self {
            Self::Words(_) => &[],
            Self::Command(cmd) => &cmd.redirects,
        }
    }

    fn has_keyword_args(self) -> bool {
        match self {
            Self::Words(_) => false,
            Self::Command(cmd) => !cmd.keyword_args.is_empty(),
        }
    }

    fn is_plain_stage(self) -> bool {
        match self {
            Self::Words(_) => true,
            Self::Command(cmd) => cmd.compound.is_none() && cmd.assignments.is_empty(),
        }
    }

    fn to_owned_command(self) -> parser::SimpleCommand<parser::Word> {
        match self {
            Self::Words(words) => parser::SimpleCommand {
                words: words.to_vec(),
                ..Default::default()
            },
            Self::Command(cmd) => cmd.clone(),
        }
    }
}

fn sole_plain_command(body: &[parser::Statement]) -> Option<SimpleRef<'_>> {
    sole_command(body).filter(|cmd| cmd.redirects().is_empty())
}

fn sole_command(body: &[parser::Statement]) -> Option<SimpleRef<'_>> {
    let [statement] = body else {
        return None;
    };
    let cmd = SimpleRef::from_statement(statement)?;
    (!statement.negated && statement.condition == parser::Condition::Always && cmd.is_plain_stage())
        .then_some(cmd)
}

// A single builtin helper can borrow the caller's variables when neither its
// operands nor its output can observe the omitted function and subshell frames.
fn wrapped_capture(
    session: &mut Session,
    call: SimpleRef<'_>,
    last: u8,
) -> Option<Result<(String, u8), &'static str>> {
    let (name, arguments) = call.words().split_first()?;
    let name = name.as_literal()?;
    let function = capture_function(session, name)?;
    if session.function_nesting_full()
        || session.shopt.extdebug
        || session.traced_functions.contains(name)
        || session.keyword && call.has_keyword_args()
    {
        return None;
    }
    let definition = function.definition.clone();
    let Some(cmd) = sole_command(definition.body.statements()) else {
        if let Some(n) = integer::capture(session, name, arguments) {
            return Some(Ok((n.to_string(), 0)));
        }
        return helper::capture(session, definition.body.statements(), arguments, last);
    };
    let (program, operands) = cmd.words().split_first()?;
    let path = program.as_literal()?;
    if path.starts_with('/')
        && cmd.redirects().is_empty()
        && arguments.is_empty()
        && !session.traps.observes_commands()
        && !session.is_exported("SHELLOPTS")
        && !session.functions.contains_key(path)
        && operands.iter().all(|arg| arg.as_literal().is_some())
    {
        return Some(crate::execute::capture_external(
            cmd.to_owned_command(),
            session,
            last,
        ));
    }
    if !can_elide_child(session)
        || session.functions.contains_key(path)
        || session.disabled_builtins.contains(path)
        || session.keyword && cmd.has_keyword_args()
    {
        return None;
    }
    let (program, operands) = if matches!(path, "builtin" | "command") {
        let (name, operands) = operands.split_first()?;
        let name = name.as_literal()?;
        if session.disabled_builtins.contains(name) {
            return None;
        }
        (name, operands)
    } else {
        (path, operands)
    };
    match program {
        "echo" | ":" | "true" | "false" => {}
        "printf" => {
            let format = operands.first()?.as_literal()?;
            if !crate::session::printf::read_only_format(format) {
                return None;
            }
        }
        _ => return None,
    }
    if !arguments
        .iter()
        .chain(operands)
        .all(|arg| inert_operand(arg, session, false))
    {
        return None;
    }
    let captured = std::cell::Cell::new(None);
    let mut env = crate::expansion::Expansion::new(session, last, &captured);
    let mut fields = Vec::with_capacity(arguments.len());
    for argument in arguments {
        env.append_fields(argument.clone(), &mut fields).ok()?;
    }
    let outer = std::mem::replace(
        &mut session.positional,
        crate::session::Positional::owned(fields.into_iter()),
    );
    let result = capture_simple(session, definition.body.statements(), Some(cmd), last, None);
    session.positional = outer;
    result
}

// Caught OS signals reset at exec. Parent handlers still run after the
// foreground wait. CHLD and inherited shell tracing can observe the child.
fn can_elide_child(session: &Session) -> bool {
    !session.traps.catches(libc::SIGCHLD)
        && !session.functrace
        && !session.errtrace
        && !session.traps.in_action()
}

fn capture_program<'a>(word: &'a parser::Word, session: &'a Session) -> Option<&'a str> {
    if let Some(name) = word.as_literal() {
        return Some(name);
    }
    if !can_elide_child(session) {
        return None;
    }
    stored_path(word, session, false).filter(|path| path.starts_with('/'))
}

fn stored_path<'a>(
    word: &'a parser::Word,
    session: &'a Session,
    allow_unquoted: bool,
) -> Option<&'a str> {
    use crate::word::{Part, Word, is_identifier};
    if let Some(name) = word.as_literal() {
        return Some(name);
    }
    let Word::Expanded(parts) = word else {
        return None;
    };
    let [Part::Parameter { name, quoted }] = parts.as_slice() else {
        return None;
    };
    if !quoted && !allow_unquoted {
        return None;
    }
    // A quoted stored pathname supplies exactly one word. Preserve resolution
    // of function overrides and the ordinary subshell for dynamic shell state.
    let path = if name.starts_with(|c: char| c.is_ascii_digit()) {
        let index = name.parse::<usize>().ok()?.checked_sub(1)?;
        session.positional.as_slice().get(index)?
    } else if is_identifier(name) && !matches!(name.as_ref(), "_" | "BASH_COMMAND" | "LINENO") {
        session.stored_scalar(name)?
    } else {
        return None;
    };
    Some(path)
}

// Field splitting and trimming may remove characters. Neither can add a
// wildcard to plain text. Backslashes can also introduce escapes in echo.
fn plain_capture_value(text: &str) -> bool {
    !text.contains(['*', '?', '[', '(', '\\'])
}

// Only a single output/status builtin with inert operands can be evaluated
// inside another substitution without observing the missing subshell scope.
fn nested_output(word: &parser::Word, session: &Session, depth: usize) -> bool {
    use crate::word::{Part, Word};
    match word {
        Word::Literal(_) => true,
        Word::Expanded(parts) => parts.iter().all(|part| match part {
            Part::Text(_) => true,
            Part::Substitution { body, quoted } if depth < 8 && body.current(session) => {
                sole_plain_command(&body.parsed).is_some_and(|cmd| {
                    cmd.words().split_first().is_some_and(|(program, args)| {
                        program.as_literal().is_some_and(|name| {
                            matches!(name, "echo" | ":" | "true" | "false")
                                && !session.functions.contains_key(name)
                                && !session.disabled_builtins.contains(name)
                        }) && args.iter().all(|arg| {
                            if *quoted || session.noglob {
                                nested_output(arg, session, depth + 1)
                            } else {
                                arg.as_literal().is_some_and(plain_capture_value)
                            }
                        })
                    })
                })
            }
            _ => false,
        }),
        Word::Declaration(_) => false,
    }
}

pub(crate) fn inert_parameter(name: &str, session: &Session) -> bool {
    matches!(name, "@" | "*" | "#")
        || (!name.is_empty() && name.bytes().all(|b| b.is_ascii_digit()))
        || (parser::is_identifier(name)
            // Eliding the whole substitution also removes a command frame.
            && !Session::capture_observes_variable(name)
            && !matches!(
                name,
                "BASH_SUBSHELL"
                    | "BASH_COMMAND"
                    | "LINENO"
                    | "SHELLOPTS"
                    | "_"
                    | "PIPESTATUS"
                    | "FUNCNAME"
                    | "BASH_LINENO"
                    | "BASH_SOURCE"
                    | "BASH_ARGV"
                    | "BASH_ARGC"
            )
            && !session.is_nameref(name))
}

// Pattern and unquoted literal segments inside a parameter operator are data.
// A top-level wildcard still goes through the ordinary pathname expansion path.
fn inert_operand(word: &parser::Word, session: &Session, operand: bool) -> bool {
    use crate::word::{Alternative, Modification, Part, Word};
    let Word::Expanded(parts) = word else {
        return matches!(word, Word::Literal(_));
    };
    // Pathname expansion can inspect the caller's stdout (even through a
    // symlink). It must run with the capture descriptor installed.
    let no_glob = operand || session.noglob;
    let inner = |w| inert_operand(w, session, true);
    let plain = |name: &str| {
        session
            .positional_value(name)
            .or_else(|| {
                session
                    .stored_or_unset_scalar(name)
                    .map(Option::unwrap_or_default)
            })
            .is_some_and(plain_capture_value)
    };
    let literal = |w: &Word| match w {
        Word::Literal(s) => plain_capture_value(s),
        Word::Expanded(parts) => parts.iter().all(|p| {
            matches!(p,
            Part::Text(s) | Part::Pattern(s) | Part::Unquoted(s) if plain_capture_value(s))
        }),
        _ => false,
    };
    parts.iter().all(|part| match part {
        Part::Text(_) => true,
        Part::Pattern(_) | Part::Unquoted(_) => operand,
        Part::Parameter { name, quoted } => {
            inert_parameter(name, session) && (*quoted || no_glob || plain(name))
        }
        Part::Trim(t) => {
            inert_parameter(&t.name, session)
                && (t.quoted || no_glob || plain(&t.name))
                && inner(&t.pattern)
        }
        Part::Alternative(alt)
            if matches!(alt.op, Alternative::Default | Alternative::Alternate) =>
        {
            inert_parameter(&alt.name, session)
                && (alt.quoted || no_glob || plain(&alt.name) && literal(&alt.word))
                && inner(&alt.word)
        }
        Part::Modify(m) if inert_parameter(&m.name, session) => {
            let protected = m.quoted || no_glob;
            match &m.operation {
                Modification::Replace {
                    pattern,
                    replacement,
                    ..
                } => {
                    (protected || plain(&m.name) && literal(replacement))
                        && inner(pattern)
                        && inner(replacement)
                }
                Modification::Case { pattern, .. } => {
                    (protected || plain(&m.name)) && inner(pattern)
                }
                Modification::Slice { offset, length } => {
                    let numeric = |w: &Word| {
                        w.as_literal()
                            .is_some_and(|s| crate::arithmetic::inert(s, session))
                    };
                    (protected || plain(&m.name))
                        && numeric(offset)
                        && length.as_ref().is_none_or(numeric)
                }
                Modification::Quote | Modification::Attributes | Modification::Escapes => protected,
                _ => false,
            }
        }
        Part::Arithmetic { expression, .. } => crate::arithmetic::inert(expression, session),
        _ => false,
    })
}

// Validate the whole list before executing any builtin. A later function,
// redirect or effectful word must send the complete substitution through fork.
fn safe_capture_word(
    word: &crate::word::Word,
    session: &Session,
    external: bool,
    plain_line: Option<usize>,
    capture_line: &std::cell::Cell<Option<usize>>,
) -> bool {
    use crate::word::{Part, Word, is_identifier};
    if inert_operand(word, session, false) {
        return true;
    }
    let Word::Expanded(parts) = word else {
        return false;
    };
    // LINENO and array arguments have separate capture rules.
    parts.iter().all(|part| match part {
        Part::Text(_) => true,
        Part::Parameter { name, quoted } => {
            if name == "LINENO"
                && !session.is_nameref(name)
                && !external
                && can_elide_child(session)
                && let Some(line) = plain_line
            {
                capture_line.set(Some(line));
                return true;
            }
            (*quoted || session.noglob) && inert_parameter(name, session)
                || name.strip_suffix("[@]").is_some_and(|base| {
                    external && *quoted && is_identifier(base) && session.stored_array(base)
                })
        }
        _ => false,
    })
}

fn capture_directory(
    session: &mut Session,
    operands: &[parser::Word],
    output: &mut Vec<u8>,
) -> Option<()> {
    // POSIX logical pwd can repair the shell's directory cache after a rename.
    if session.posix {
        return None;
    }
    let physical = match operands {
        [] => session.physical,
        [opt] => match opt.as_literal()? {
            "-P" => true,
            "-L" => false,
            _ => return None,
        },
        _ => return None,
    };
    session.capture_pwd(physical, output).ok()?;
    Some(())
}

fn capture_query(
    session: &mut Session,
    cmd: SimpleRef<'_>,
    last: u8,
) -> Option<Result<(String, u8), &'static str>> {
    let (name, operands) = cmd.words().split_first()?;
    let name = name.as_literal()?;
    if !matches!(name, "pwd" | "type" | "command" | "compgen")
        || session.functions.contains_key(name)
        || session.disabled_builtins.contains(name)
        || session.keyword && cmd.has_keyword_args()
        || session.noexec
        || session.traps.observes_commands()
        || !can_elide_child(session)
    {
        return None;
    }
    let mut output = Vec::new();
    let status = if name == "compgen" {
        let args = capture_arguments(operands, session, last)?;
        crate::completion_spec::capture_candidates(session, &args, last, &mut output)?
    } else if name == "pwd" {
        capture_directory(session, operands, &mut output)?;
        0
    } else {
        if name == "command"
            && !operands.first()?.as_literal().is_some_and(|opt| {
                opt.strip_prefix('-').is_some_and(|s| {
                    s.contains(['v', 'V']) && s.bytes().all(|b| matches!(b, b'v' | b'V' | b'p'))
                })
            })
        {
            return None;
        }
        if name == "command" && session.posix {
            return None;
        }
        let words = capture_arguments(cmd.words(), session, last)?;
        crate::execute::describe_words(&words, false, session, false, &mut |chunk| {
            if output.is_empty() {
                std::mem::swap(&mut output, chunk);
            } else {
                output.append(chunk);
            }
            0
        })
    };
    Some(captured_output(output, status))
}

// A cloned session isolates simple assignments, but cannot undo OS effects.
// In particular, switching BASH_XTRACEFD can close a descriptor and an
// array subscript can run commands or arithmetic with further assignments.
fn printf_target_needs_child(mut words: &[String], session: &Session) -> bool {
    let mut target = None;
    loop {
        match crate::session::printf::next_target(&mut words) {
            Ok(Some(name)) => target = Some(name),
            Ok(None) => break,
            Err(_) => return false,
        }
    }
    if target.is_some_and(|name| !session.discarded_printf_target(name)) {
        return true;
    }
    // Dynamic widths and repeated formats can move %n to any operand.
    words.split_first().is_some_and(|(format, values)| {
        crate::session::printf::may_assign_count(format)
            && values
                .iter()
                .any(|v| parser::is_identifier(v) && !session.discarded_printf_target(v))
    })
}

// Borrow values from the parsed list. Dropping this overlay discards all
// assignments, including when an unsupported command requires a real child.
#[derive(Default)]
struct LocalWords<'a>(foldhash::HashMap<&'a str, &'a str>);

impl<'a> LocalWords<'a> {
    fn value(&self, word: &'a parser::Word) -> Option<&'a str> {
        if word.quoted_parameter() {
            self.0.get(word.single_parameter()?).copied()
        } else {
            word.as_literal()
        }
    }

    // File predicates need an additional check when stdout is a capture pipe.
    fn test(&self, name: &str, args: &'a [parser::Word]) -> Option<(&'a str, &'a str)> {
        let (op, arg) = match (name, args) {
            ("test", [op, arg]) => (op, arg),
            ("[", [op, arg, end]) if end.as_literal() == Some("]") => (op, arg),
            _ => return None,
        };
        let (op, arg) = (op.as_literal()?, self.value(arg)?);
        match op {
            "-n" | "-z" => Some((op, arg)),
            "-d" | "-f" | "-s" | "-e" | "-L" | "-h" | "-r" | "-w" | "-x"
                if !arg.starts_with("/dev/") && !arg.starts_with("/proc/") =>
            {
                Some((op, arg))
            }
            _ => None,
        }
    }
}

// A symlink or virtual directory can expose the child's stdout instead
// of the parent's. Inspect one direct entry without following links, and
// use that same snapshot for the predicate.
fn captured_file_test(op: &str, arg: &str) -> Option<bool> {
    if arg.contains('/')
        || matches!(op, "-r" | "-w" | "-x")
        || !regular_storage(|info| unsafe { libc::statfs(c".".as_ptr(), info) })
    {
        return None;
    }
    entry_test(libc::AT_FDCWD, op, arg)
}

fn entry_test(fd: std::os::fd::RawFd, op: &str, arg: &str) -> Option<bool> {
    if !matches!(op, "-e" | "-d" | "-f" | "-L" | "-h" | "-s") {
        return None;
    }
    let arg = std::ffi::CString::new(arg).ok()?;
    let mut stat = std::mem::MaybeUninit::uninit();
    if unsafe {
        libc::fstatat(
            fd,
            arg.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        return None;
    }
    let stat = unsafe { stat.assume_init() };
    let kind = stat.st_mode & libc::S_IFMT;
    Some(match op {
        "-L" | "-h" => kind == libc::S_IFLNK,
        _ if kind == libc::S_IFLNK => return None,
        "-e" => true,
        "-f" => kind == libc::S_IFREG,
        "-d" => kind == libc::S_IFDIR,
        "-s" => stat.st_size != 0,
        _ => return None,
    })
}

fn capture_simple(
    session: &mut Session,
    body: &[parser::Statement],
    single: Option<SimpleRef<'_>>,
    last: u8,
    site_line: Option<usize>,
) -> Option<Result<(String, u8), &'static str>> {
    use crate::word::Word;
    if body.is_empty()
        // Even implicit field splitting can advance the parent's RANDOM via IFS.
        || session.is_nameref("IFS")
        || single.is_none() && session.pending_path.is_some()
        || session.traps.catches(libc::SIGCHLD)
        || session.xtrace
        || session.functrace && session.traps.debug_handler()
        || session.nounset
        || session.errexit && session.shopt.inherit_errexit
        || session.errtrace && session.traps.error_handler()
    {
        return None;
    }
    let plain = single.filter(|cmd| cmd.redirects().is_empty());
    if let Some(cmd) = plain
        && (!session.keyword || !cmd.has_keyword_args())
        && let [name, flag, names @ ..] = cmd.words()
        && name.as_literal() == Some("trap")
        && (flag.as_literal() == Some("-p") || flag.as_literal() == Some("-P") && !names.is_empty())
        && names
            .iter()
            .all(|word| word.as_literal().is_some_and(|s| !s.starts_with('-')))
        && !session.functions.contains_key("trap")
        && !session.disabled_builtins.contains("trap")
    {
        let mut out = Vec::new();
        let status = session.traps.list(
            names.iter().map(|word| word.as_literal().unwrap()),
            &mut out,
            session.posix && flag.as_literal() == Some("-p"),
            flag.as_literal() == Some("-P"),
            session.posix,
        );
        return Some(captured_output(out, status));
    }
    if let Some(cmd) = plain
        && let Some(result) = capture_query(session, cmd, last)
    {
        return Some(result);
    }
    let plain_line = plain.map(|_| site_line.unwrap_or(body[0].location.line()));
    let capture_line = std::cell::Cell::new(None);
    let command = |cmd: SimpleRef<'_>| {
        if session.keyword && cmd.has_keyword_args() {
            return None;
        }
        let (first, args) = cmd.words().split_first()?;
        let first = capture_program(first, session)?;
        let (program, args) = if matches!(first, "command" | "builtin") {
            let (target, args) = args.split_first()?;
            let target = target.as_literal()?;
            if target.starts_with('-')
                || session.disabled_builtins.contains(target)
                || first == "builtin" && crate::execute::can_capture_external(target)
            {
                return None;
            }
            (target, args)
        } else {
            (first, args)
        };
        if !cmd.is_plain_stage()
            || session.functions.contains_key(first)
            || session.disabled_builtins.contains(first)
        {
            return None;
        }
        let external = match program {
            "jobs"
                if body.len() == 1
                    && session.jobs.is_empty()
                    && !session.traps.observes_commands()
                    && (args.is_empty()
                        || matches!(args, [flag] if flag.as_literal() == Some("-p"))) =>
            {
                false
            }
            "jobs" => return None,
            // Locale and timezone lookups through an array nameref can
            // evaluate subscripts, even when printf only produces output.
            "printf"
                if ["LC_ALL", "LC_CTYPE", "LC_NUMERIC", "LANG", "TZ", "TZDIR"]
                    .iter()
                    .any(|name| session.is_nameref(name)) =>
            {
                return None;
            }
            "printf" if body.len() > 1 => {
                // A dynamic format, -v or a %n conversion can assign a variable
                // used by the next command. Keep such lists in a real subshell.
                let fmt = args.first()?.as_literal()?;
                if !crate::session::printf::read_only_format(fmt) {
                    return None;
                }
                false
            }
            "printf" | "echo" | ":" | "true" | "false" => false,
            // A child drops monitor mode and normally clears errexit. An exported
            // SHELLOPTS lets even a literal external command observe those changes.
            _ if body.len() == 1
                && crate::execute::can_capture_external(program)
                && !session.functions.contains_key("command_not_found_handle")
                && !((session.verbose || session.errexit || session.jobs.controlling())
                    && session.is_exported("SHELLOPTS")) =>
            {
                true
            }
            _ => return None,
        };
        if !args.iter().all(|arg| {
            safe_capture_word(arg, session, external, plain_line, &capture_line)
                // A potentially assigning printf may still need a child
                // after field expansion. Do not replay a nested diagnostic.
                || (program != "printf" || args.first().and_then(Word::as_literal)
                    .is_some_and(crate::session::printf::read_only_format))
                    && can_elide_child(session) && nested_output(arg, session, 0)
        }) {
            return None;
        }
        let safe = match cmd.redirects() {
            [] => true,
            [r] if !external => {
                // The string-only formatter never writes a diagnostic. Open the
                // device after expansion, exactly where the redirect takes effect.
                body.len() == 1
                    && !session.noclobber
                    && program == "printf"
                    && matches!(
                        args.first().and_then(Word::as_literal),
                        Some("%s" | "%s\n" | "%s\\n")
                    )
                    && r.variable.is_none()
                    && r.fd == 2
                    && r.target == parser::Target::Write
                    && r.word.as_literal() == Some("/dev/null")
            }
            // A redirected external command has a substitution shell as its
            // observable parent, including for here-input and /dev/null.
            _ => false,
        };
        safe.then_some(())
    };
    // A pipeline reader can observe the substitution shell as its
    // parent, even when the producer fits in an empty pipe.
    if !body.iter().all(|s| {
        !s.negated && SimpleRef::from_statement(s).is_some_and(|cmd| command(cmd).is_some())
    }) {
        if let Some(cmd) = plain {
            return wrapped_capture(session, cmd, last);
        }
        let mut output = Vec::new();
        let code = isolated_list(session, body, last, Some(&mut output))?;
        return Some(captured_output(output, code));
    }
    let mut output = Vec::new();
    let mut code = last;
    let mut fields = Vec::new();
    for statement in body {
        if !statement.condition.allows(code) {
            continue;
        }
        let cmd = SimpleRef::from_statement(statement).unwrap();
        let all_words = cmd.words();
        let words = if matches!(all_words[0].as_literal(), Some("command" | "builtin")) {
            &all_words[1..]
        } else {
            all_words
        };
        let name = words[0].as_literal();
        if name == Some("jobs") {
            return Some(Ok((String::new(), 0)));
        }
        if !matches!(name, Some("echo" | "printf" | ":" | "true" | "false")) {
            return Some(crate::execute::capture_external(
                cmd.to_owned_command(),
                session,
                last,
            ));
        }
        let captured = std::cell::Cell::new(None);
        let original = session.signal_line;
        if let Some(line) = capture_line.get() {
            session.signal_line = Some(line);
        }
        let mut env = crate::expansion::Expansion::new(session, code, &captured);
        fields.clear();
        let expanded = words[1..]
            .iter()
            .try_for_each(|arg| env.append_fields(arg.clone(), &mut fields));
        session.signal_line = original;
        if let Err(error) = expanded {
            // Earlier commands may already have printed a diagnostic. Finish
            // the validated list with the ordinary expansion error recovery.
            error.report("");
            match error.flow(session) {
                Flow::Continue(status) => {
                    code = status;
                    continue;
                }
                flow => return Some(captured_output(output, flow.child_status())),
            }
        }
        if name == Some("printf") && printf_target_needs_child(&fields, session) {
            // Only a single mutating printf can get here; its arguments were
            // checked above for side effects before their expansion.
            return None;
        }
        if !cmd.redirects().is_empty() {
            let device = crate::execute::open_null_device(libc::O_WRONLY)?;
            // A real substitution needs two free descriptors for its capture pipe.
            // Defer to it on descriptor exhaustion or an unusual device.
            device.try_clone().ok()?;
        }
        code = match name.unwrap() {
            "echo" => {
                crate::builtins::echo_into(&fields, &mut output, session);
                0
            }
            "printf" => crate::session::printf::run(session, &fields, Some(&mut output)),
            "true" | ":" => 0,
            "false" => 1,
            _ => unreachable!(),
        };
    }
    Some(captured_output(output, code))
}

fn input_only(cmd: &parser::SimpleCommand<parser::Word>) -> Option<&parser::Word> {
    let [redirect] = cmd.redirects.as_slice() else {
        return None;
    };
    (redirect.variable.is_none()
        && redirect.fd == 0
        && redirect.target == parser::Target::Read
        && cmd.words.is_empty())
    .then_some(&redirect.word)
}

// A directory handle pins the same directory through a rename without
// changing the process cwd. Keep failures and virtual files in a real child.
fn directory_query(
    session: &Session,
    path: &str,
    next: &parser::Statement,
    capture: Option<&mut Vec<u8>>,
) -> Option<u8> {
    use std::os::unix::fs::OpenOptionsExt;
    if next.condition != parser::Condition::Success || next.negated {
        return None;
    }
    let cmd = SimpleRef::from_statement(next)?;
    if !cmd.is_plain_stage()
        || !cmd.redirects().is_empty()
        || session.keyword && cmd.has_keyword_args()
    {
        return None;
    }
    let (program, args) = cmd.words().split_first()?;
    let name = program.as_literal()?;
    if !matches!(name, "pwd" | "test" | "[")
        || session.functions.contains_key(name)
        || session.disabled_builtins.contains(name)
    {
        return None;
    }
    let dir = session.isolated_directory(path)?;
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(&dir)
        .ok()?;
    let fd = file.as_raw_fd();
    if !regular_storage(|info| unsafe { libc::fstatfs(fd, info) }) {
        return None;
    }
    // A successful relative lookup already required directory search
    // permission. pwd has no lookup, so check it explicitly.
    if name == "pwd" {
        if !args.is_empty()
            || unsafe { libc::faccessat(fd, c".".as_ptr(), libc::X_OK, libc::AT_EACCESS) } != 0
        {
            return None;
        }
        let out = capture?;
        out.extend_from_slice(dir.to_str()?.as_bytes());
        out.push(b'\n');
        return Some(0);
    }
    let (op, arg) = LocalWords::default().test(name, args)?;
    if arg.contains('/') {
        return None;
    }
    Some(u8::from(!entry_test(fd, op, arg)?))
}

// Buffer captured output privately. Only the final command may write to
// stdout, so falling back to a real child cannot duplicate any output.
fn isolated_list(
    session: &mut Session,
    body: &[parser::Statement],
    mut status: u8,
    mut capture: Option<&mut Vec<u8>>,
) -> Option<u8> {
    if session.jobs.controlling()
        || session.xtrace
        || session.noexec
        || session.traps.in_action()
        || session.traps.catches(libc::SIGCHLD)
        || session.traps.debug_handler()
        || session.traps.error_handler()
    {
        return None;
    }
    // Trace inheritance alone cannot run a hook. With other signal handlers
    // or errexit, keep writes in a child and shortcut only inert commands.
    let status_only = session.errexit || session.traps.observes_commands();
    let mut locals = LocalWords::default();
    for (i, statement) in body.iter().enumerate() {
        if !statement.condition.allows(status) {
            continue;
        }
        if statement.negated {
            return None;
        }
        if let parser::Command::LiteralAssignment(text, len) = &statement.command
            && session.capture_local(&text[..len.get() as usize])
        {
            let end = len.get() as usize;
            locals.0.insert(&text[..end], &text[end + 1..]);
            status = 0;
            continue;
        }
        let (words, has_keywords): (&[parser::Word], bool) = match &statement.command {
            parser::Command::Simple(words) => (words, false),
            _ => {
                let cmd = statement.single_stage()?;
                if cmd.compound.is_some() || !cmd.redirects.is_empty() {
                    return None;
                }
                if !cmd.assignments.is_empty() {
                    if !cmd.words.is_empty() {
                        return None;
                    }
                    for (k, v) in &cmd.assignments {
                        let parser::Assignment::Scalar(w) = v else {
                            return None;
                        };
                        if !session.capture_local(k) {
                            return None;
                        }
                        locals.0.insert(k, w.as_literal()?);
                    }
                    status = 0;
                    continue;
                }
                (&cmd.words, !cmd.keyword_args.is_empty())
            }
        };
        let (program, operands) = words.split_first()?;
        let name = program.as_literal()?;
        if session.functions.contains_key(name)
            || session.disabled_builtins.contains(name)
            || session.keyword && has_keywords
            || !operands.iter().all(|w| locals.value(w).is_some())
        {
            return None;
        }
        let last = i + 1 == body.len();
        status = match name {
            "cd" if i == 0 && body.len() == 2 && !status_only && can_elide_child(session) => {
                let [dir] = operands else {
                    return None;
                };
                return directory_query(session, dir.as_literal()?, &body[1], capture);
            }
            ":" | "true" => 0,
            // With errexit an earlier failure may skip the remaining list.
            "false" if last || !session.errexit => 1,
            "test" | "[" if last || !session.errexit => {
                let (op, arg) = locals.test(name, operands)?;
                let yes = if capture.is_some() && !matches!(op, "-n" | "-z") {
                    captured_file_test(op, arg)?
                } else {
                    crate::builtins::unary(op, arg, session).ok()?
                };
                u8::from(!yes)
            }
            "exit" if last => match operands {
                [] => status,
                [n] => n.as_literal()?.parse::<u8>().ok()?,
                _ => return None,
            },
            "pwd" if !status_only && can_elide_child(session) => {
                capture_directory(session, operands, capture.as_deref_mut()?)?;
                0
            }
            "echo" | "printf" if (last || capture.is_some()) && !status_only => {
                if name == "printf"
                    && !matches!(operands.first()?.as_literal()?, "%s" | "%s\n" | "%s\\n")
                {
                    return None;
                }
                if capture.is_none() && !foreground_output() {
                    return None;
                }
                let args: Vec<_> = operands
                    .iter()
                    .map(|w| locals.value(w).unwrap().to_owned())
                    .collect();
                if name == "echo" {
                    if let Some(out) = capture.as_deref_mut() {
                        crate::builtins::echo_into(&args, out, session);
                        0
                    } else {
                        crate::builtins::echo(&args, session)
                    }
                } else {
                    crate::session::printf::run(session, &args, capture.as_deref_mut())
                }
            }
            _ => return None,
        };
    }
    Some(status)
}

// A broken pipe or a file-size limit can terminate a real child by signal.
// Do not expose the parent shell to those signals on an output shortcut.
fn foreground_output() -> bool {
    let mut st = unsafe { std::mem::zeroed::<libc::stat>() };
    if unsafe { libc::fstat(1, &mut st) } != 0 {
        return false;
    }
    match st.st_mode & libc::S_IFMT {
        libc::S_IFREG => {
            let mut limit = unsafe { std::mem::zeroed::<libc::rlimit>() };
            unsafe {
                libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) == 0
                    && limit.rlim_cur == libc::RLIM_INFINITY
            }
        }
        libc::S_IFCHR => {
            if unsafe { crate::sys::tcgetpgrp(1) == crate::sys::getpgrp() } {
                return true;
            }
            let mut null = unsafe { std::mem::zeroed::<libc::stat>() };
            unsafe {
                libc::stat(c"/dev/null".as_ptr(), &mut null) == 0
                    && null.st_mode & libc::S_IFMT == libc::S_IFCHR
                    && st.st_rdev == null.st_rdev
            }
        }
        _ => false,
    }
}

pub(crate) fn explicit_body(
    session: &mut Session,
    mut body: &[parser::Statement],
    status: u8,
) -> Flow {
    while let [stmt] = body
        && !stmt.negated
        && stmt.condition == parser::Condition::Always
        && let parser::Command::Subshell(inner) = &stmt.command
        && !session.traps.observes_commands()
    {
        session.enter_subshell();
        body = inner;
    }
    crate::eval::borrowed_program(session, body, status, true)
}

pub fn launch_group(
    session: &mut Session,
    body: Vec<parser::Statement>,
    status: u8,
    background: bool,
    parenthesized: bool,
) -> Flow {
    if !background && let Some(code) = isolated_list(session, &body, status, None) {
        return Flow::Continue(code);
    }
    launch_list(session, background, parenthesized, |s| {
        if parenthesized {
            explicit_body(s, &body, status)
        } else {
            execute_program(s, body, status, true)
        }
    })
}

pub(crate) fn launch_borrowed(
    session: &mut Session,
    body: &[parser::Statement],
    status: u8,
) -> Flow {
    if let Some(code) = isolated_list(session, body, status, None) {
        return Flow::Continue(code);
    }
    launch_list(session, false, true, |s| explicit_body(s, body, status))
}

pub(crate) fn launch_list(
    session: &mut Session,
    background: bool,
    parenthesized: bool,
    run: impl FnOnce(&mut Session) -> Flow,
) -> Flow {
    let _interrupt = crate::traps::ForegroundInterrupt::new(session, !background);
    let mut launch = session.jobs.launch(background, false);
    let pid = match session.fork_shell_then(|session| launch.child(&mut session.traps)) {
        Ok(pid) => pid,
        Err(e) => {
            diagnostic!("fork: {e}");
            return Flow::Continue(1);
        }
    };
    if pid == 0 {
        if background && launch.group.is_none() && (session.posix || !session.stdin_redirected) {
            let fd = unsafe { libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY) };
            if fd < 0 || unsafe { libc::dup2(fd, 0) } < 0 {
                unsafe { libc::_exit(1) }
            }
            if fd != 0 {
                unsafe {
                    libc::close(fd);
                }
            }
        }
        session.enter_subshell();
        crate::input::enter_compound_child();
        session.parenthesized_subshell = parenthesized;
        session.pipeline_subshell = false;
        crate::execute::coprocess::after_fork(session);
        session.jobs.forked(false);
        session.command_string = false;
        let code = run(session).child_status();
        crate::subshell::exit_child(session, code)
    }
    launch.parent(pid);
    if launch.group.is_none() && !background {
        return Flow::Continue(crate::execute::wait_foreground(pid, session).unwrap_or(1));
    }
    match session.jobs.finish(
        launch,
        vec![Ok(pid)],
        session
            .current_command
            .as_ref()
            .map_or_else(|| "command list".into(), |location| location.text().into()),
        Box::default(),
        false,
        &mut session.pipe_status,
    ) {
        Ok((code, pid)) => {
            if background {
                session.last_background = pid;
            }
            Flow::Continue(code)
        }
        Err(e) => {
            diagnostic!("{e}");
            Flow::Continue(1)
        }
    }
}

/// Run shell EXIT handling before terminating the forked process.
pub(crate) fn exit_child(session: &mut Session, code: u8) -> ! {
    let code = crate::traps::finish(session, code);
    unsafe { libc::_exit(i32::from(code)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::fd::OwnedFd;

    #[test]
    fn capture_uses_eof_when_the_size_hint_is_stale() {
        for hint in [1, 5, 4096] {
            let (reader, mut writer) = io::pipe().unwrap();
            writer.write_all(b"hello").unwrap();
            drop(writer);
            let mut bytes = Vec::new();
            read_regular_file(
                &std::fs::File::from(OwnedFd::from(reader)),
                hint,
                &mut bytes,
            )
            .unwrap();
            assert_eq!(bytes, b"hello");
        }
    }

    #[test]
    fn trimmed_capture_releases_the_large_input_buffer() {
        let mut bytes = vec![b'\n'; 1024 * 1024];
        bytes[0] = b'x';
        let (text, _) = captured_output(bytes, 0).unwrap();
        assert_eq!(text, "x");
        assert!(text.capacity() < 8192);
    }
}
