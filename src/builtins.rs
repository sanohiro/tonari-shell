pub(crate) mod control;
pub(crate) mod escapes;
pub(crate) mod flags;
pub(crate) mod limits;
pub(crate) mod umask;

use std::ffi::CString;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::Path;

use crate::Session;

// A shell must observe write errors even when fd 1 was closed by its caller.
pub(crate) struct StdoutFd<'a>(pub Option<&'a str>);

pub(crate) struct OutputFd(pub libc::c_int);

impl Write for OutputFd {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        // Darwin rejects a single write(2) longer than INT_MAX with EINVAL.
        let len = bytes.len().min(libc::c_int::MAX as usize - 1);
        let n = unsafe { libc::write(self.0, bytes.as_ptr().cast(), len) };
        if n >= 0 {
            Ok(n as usize)
        } else {
            Err(io::Error::last_os_error())
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Write for StdoutFd<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let result = OutputFd(libc::STDOUT_FILENO).write(bytes);
        let Err(error) = &result else { return result };
        if error.kind() != io::ErrorKind::Interrupted
            && !(error.kind() == io::ErrorKind::BrokenPipe && crate::traps::terminating_pipe())
            && let Some(name) = self.0.take()
        {
            diagnostic!("{name}: write error: {}", os_message(error));
        }
        result
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn os_message(error: &io::Error) -> String {
    let text = error.to_string();
    match text.rsplit_once(" (os error ") {
        Some((message, _)) if error.raw_os_error().is_some() => message.to_owned(),
        _ => text,
    }
}

pub(crate) fn stdout_for(name: &str) -> io::LineWriter<StdoutFd<'_>> {
    io::LineWriter::new(StdoutFd(Some(name)))
}

// Bulk listings check flush at completion and before any interleaved diagnostic.
pub(crate) fn listing_stdout(name: &str) -> io::BufWriter<StdoutFd<'_>> {
    io::BufWriter::new(StdoutFd(Some(name)))
}

pub(crate) fn write_stdout_for(name: &str, bytes: &[u8]) -> u8 {
    u8::from(StdoutFd(Some(name)).write_all(bytes).is_err())
}

// A nested builtin can take its own buffer while the outer one is rendering.
thread_local! {
    pub(crate) static OUTPUT_BUFFER: std::cell::Cell<Vec<u8>> = const { std::cell::Cell::new(Vec::new()) };
}

pub(crate) fn release_output_buffer(mut output: Vec<u8>) {
    if output.capacity() <= 4096 {
        output.clear();
        OUTPUT_BUFFER.set(output);
    }
}

pub(crate) fn write_buffered_stdout(name: &str, output: Vec<u8>, written: usize) -> u8 {
    let status = write_stdout_for(name, &output[written..]);
    release_output_buffer(output);
    status
}

pub fn echo(args: &[String], session: &Session) -> u8 {
    match args {
        [] => write_stdout_for("echo", b"\n"),
        [word]
            if word.len() < 128
                && !word.starts_with('-')
                && (!session.shopt.xpg_echo || !word.contains('\\')) =>
        {
            let mut line = [0; 128];
            line[..word.len()].copy_from_slice(word.as_bytes());
            line[word.len()] = b'\n';
            write_stdout_for("echo", &line[..=word.len()])
        }
        _ => {
            let mut out = OUTPUT_BUFFER.take();
            echo_into(args, &mut out, session);
            write_buffered_stdout("echo", out, 0)
        }
    }
}

pub(crate) fn echo_into(args: &[String], out: &mut Vec<u8>, session: &Session) {
    let mut newline = true;
    let mut escapes = session.shopt.xpg_echo;
    let mut args = args.iter().peekable();
    while !(session.posix && session.shopt.xpg_echo)
        && let Some(arg) = args.peek()
    {
        let Some(options) = arg.strip_prefix('-') else {
            break;
        };
        if options.is_empty() || !options.bytes().all(|c| matches!(c, b'n' | b'e' | b'E')) {
            break;
        }
        for flag in options.bytes() {
            match flag {
                b'n' => newline = false,
                b'e' => escapes = true,
                _ => escapes = false,
            }
        }
        args.next();
    }
    for (i, arg) in args.enumerate() {
        if i != 0 {
            out.push(b' ');
        }
        if escapes {
            if !escapes::decode(arg.as_bytes(), out, escapes::Mode::Echo, |_| {}) {
                newline = false;
                break;
            }
        } else {
            out.extend_from_slice(arg.as_bytes());
        }
    }
    if newline {
        out.push(b'\n');
    }
}

pub(crate) enum TestError {
    Syntax(std::borrow::Cow<'static, str>),
    Index(&'static str),
}

impl<T: Into<std::borrow::Cow<'static, str>>> From<T> for TestError {
    fn from(value: T) -> Self {
        Self::Syntax(value.into())
    }
}

impl TestError {
    pub(crate) fn report(self, command: &str, session: &Session) -> crate::Flow {
        match self {
            Self::Syntax(msg) => {
                diagnostic!("{command}: {msg}");
                crate::Flow::Continue(2)
            }
            Self::Index(msg) => {
                diagnostic!("{command}: {msg}");
                if session.command_string && !session.interactive {
                    crate::Flow::Exit(1)
                } else {
                    crate::Flow::Unwind(1)
                }
            }
        }
    }
}

pub fn test(words: &[String], session: &mut Session) -> crate::Flow {
    let mut args = &words[1..];
    if words[0] == "[" {
        if args.last().map(String::as_str) != Some("]") {
            diagnostic!("[: missing ]");
            return crate::Flow::Continue(2);
        }
        args = &args[..args.len() - 1];
    }
    match test_args(args, session) {
        Ok(value) => crate::Flow::Continue(u8::from(!value)),
        Err(err) => err.report(&words[0], session),
    }
}

fn test_args(args: &[String], session: &mut Session) -> Result<bool, TestError> {
    match args {
        [] => return Ok(false),
        [s] => return Ok(!s.is_empty()),
        [op, value] if op == "!" => return Ok(value.is_empty()),
        [op, value] => return unary(op, value, session),
        [left, op, right] if binary_op(op) => return binary(left, op, right).map_err(Into::into),
        [left, op, right] if op == "-a" => return Ok(!left.is_empty() && !right.is_empty()),
        [left, op, right] if op == "-o" => return Ok(!left.is_empty() || !right.is_empty()),
        [first, rest @ ..] if first == "!" && args.len() <= 4 => {
            return Ok(!test_args(rest, session)?);
        }
        [open, value, close] if open == "(" && close == ")" => return Ok(!value.is_empty()),
        [_, op, _] => return Err(format!("{op}: binary operator expected").into()),
        [open, a, b, close] if open == "(" && close == ")" => {
            return if a == "!" {
                Ok(b.is_empty())
            } else {
                unary(a, b, session)
            };
        }
        _ => {}
    }
    // test's legacy expression grammar groups parentheses and binds -a more
    // tightly than -o. A word used as a unary operand may itself look like an operator.
    let mut tokens = args;
    let result = disjunction(&mut tokens, session)?;
    if tokens.is_empty() {
        Ok(result)
    } else {
        Err("unexpected argument".into())
    }
}

fn disjunction(tokens: &mut &[String], session: &mut Session) -> Result<bool, TestError> {
    let mut result = conjunction(tokens, session)?;
    while tokens.first().is_some_and(|s| s == "-o") {
        *tokens = &tokens[1..];
        result |= conjunction(tokens, session)?;
    }
    Ok(result)
}

fn conjunction(tokens: &mut &[String], session: &mut Session) -> Result<bool, TestError> {
    let mut result = primary(tokens, session)?;
    while tokens.first().is_some_and(|s| s == "-a") {
        *tokens = &tokens[1..];
        result &= primary(tokens, session)?;
    }
    Ok(result)
}

fn primary(tokens: &mut &[String], session: &mut Session) -> Result<bool, TestError> {
    let mut negate = false;
    while tokens.first().is_some_and(|word| word == "!") {
        *tokens = &tokens[1..];
        negate = !negate;
    }
    primary_operand(tokens, session).map(|value| value ^ negate)
}

fn primary_operand(tokens: &mut &[String], session: &mut Session) -> Result<bool, TestError> {
    let (first, rest) = tokens.split_first().ok_or("argument expected")?;
    *tokens = rest;
    if let [op, right, tail @ ..] = rest
        && first != "("
        && first != "!"
        && binary_op(op)
    {
        *tokens = tail;
        return binary(first, op, right).map_err(Into::into);
    }
    if first == "(" {
        if crate::stack_budget_exceeded() {
            return Err("conditional expression nested too deeply".into());
        }
        // Bash 5.3 applies the POSIX small-arity rules inside parentheses.
        // Stop scanning as soon as the group cannot qualify.
        let mut level = 1;
        let close = (session.shopt.compat > 52)
            .then(|| {
                rest.iter()
                    .skip(1)
                    .take(4)
                    .position(|word| {
                        match word.as_str() {
                            "(" => level += 1,
                            ")" => level -= 1,
                            _ => (),
                        }
                        level == 0
                    })
                    .map(|n| n + 1)
            })
            .flatten();
        let value = if let Some(n @ 1..=4) = close {
            *tokens = &rest[n..];
            test_args(&rest[..n], session)?
        } else {
            disjunction(tokens, session)?
        };
        if tokens.first().is_none_or(|v| v != ")") {
            return Err("missing )".into());
        }
        *tokens = &tokens[1..];
        return Ok(value);
    }
    if let Some(op) = crate::parser::unary_test_operator(Some(first))
        && let Some((arg, tail)) = rest.split_first()
    {
        if op == "-t" && !session.posix && matches!(arg.as_str(), "-a" | "-o") {
            // Legacy test expressions allow a bare -t before a boolean connector.
            return unary(op, "1", session);
        }
        *tokens = tail;
        return unary(op, arg, session);
    }
    Ok(!first.is_empty())
}

fn binary_op(op: &str) -> bool {
    matches!(
        op,
        "=" | "=="
            | "!="
            | "<"
            | ">"
            | "-eq"
            | "-ne"
            | "-gt"
            | "-ge"
            | "-lt"
            | "-le"
            | "-nt"
            | "-ot"
            | "-ef"
    )
}

pub(crate) fn integer_operand(text: &str) -> Option<i64> {
    text.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\x0b')
        .parse()
        .ok()
}

pub(crate) fn integer_in_range<T: TryFrom<i64>>(text: &str) -> Option<T> {
    T::try_from(integer_operand(text)?).ok()
}

pub(crate) fn binary(
    left: &str,
    op: &str,
    right: &str,
) -> Result<bool, std::borrow::Cow<'static, str>> {
    Ok(match op {
        "=" | "==" => left == right,
        "!=" => left != right,
        "<" => left < right,
        ">" => left > right,
        "-nt" | "-ot" | "-ef" => {
            let a = fs::metadata(left).ok();
            let b = fs::metadata(right).ok();
            match (op, a, b) {
                ("-nt", Some(a), Some(b)) => a.modified().ok() > b.modified().ok(),
                ("-ot", Some(a), Some(b)) => a.modified().ok() < b.modified().ok(),
                ("-ef", Some(a), Some(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
                ("-nt", Some(_), None) | ("-ot", None, Some(_)) => true,
                _ => false,
            }
        }
        _ => {
            let a = integer_operand(left).ok_or_else(|| format!("{left}: integer expected"))?;
            let b = integer_operand(right).ok_or_else(|| format!("{right}: integer expected"))?;
            match op {
                "-eq" => a == b,
                "-ne" => a != b,
                "-gt" => a > b,
                "-ge" => a >= b,
                "-lt" => a < b,
                _ => a <= b,
            }
        }
    })
}

pub(crate) fn variable_set(
    session: &mut Session,
    arg: &str,
    literal_key: bool,
) -> Result<bool, TestError> {
    if let Some(n) = integer_operand(arg) {
        return Ok(usize::try_from(n).is_ok_and(|n| n <= session.positional.len()));
    }
    if let Some((name, expr)) = crate::session::array::subscript(arg) {
        let resolved = session.reference_name(name)?;
        let name = resolved.as_ref();
        let associative = session.is_associative(name);
        if matches!(expr, "*" | "@") && (!associative || session.shopt.compat <= 51) {
            return Ok(session
                .stored_array_len(name)
                .map_or_else(|| !session.indices(name).is_empty(), |len| len != 0));
        }
        if !associative {
            if !Session::valid_reference_target(arg) {
                return Ok(false);
            }
            let n = crate::arithmetic::data_index(expr, session).map_err(TestError::Index)?;
            let i = if n < 0 && !session.array_parameter(name) {
                None
            } else {
                session.relative_index(name, n).ok()
            };
            let Some(i) = i else {
                diagnostic!("{arg}: bad array subscript");
                return Ok(false);
            };
            return Ok(session.element(name, i).is_some());
        }
        if literal_key {
            return Ok(!expr.is_empty() && session.assoc_value(name, expr).is_some());
        }
        if !Session::valid_reference_target(arg) {
            return Ok(false);
        }
        let key = session.subscript_key(expr)?;
        return Ok(session.assoc_value(name, &key).is_some());
    }
    Ok(session.get(arg).is_some())
}

pub(crate) fn unary(op: &str, arg: &str, session: &mut Session) -> Result<bool, TestError> {
    match op {
        "-n" => return Ok(!arg.is_empty()),
        "-z" => return Ok(arg.is_empty()),
        "-R" => return Ok(session.is_nameref(arg)),
        "-o" => return Ok(session.set_option_enabled(arg)),
        "-v" => {
            return variable_set(session, arg, session.shopt.array_expand_once);
        }
        "-t" => {
            let number = match integer_operand(arg) {
                Some(number) => number,
                None if session.posix => return Ok(false),
                None => return Err(format!("{arg}: integer expected").into()),
            };
            return Ok(i32::try_from(number).is_ok_and(|fd| unsafe { crate::sys::isatty(fd) == 1 }));
        }
        "-L" | "-h" => return Ok(Path::new(arg).is_symlink()),
        "-r" | "-w" | "-x" => {
            let path = CString::new(arg).map_err(|_| "invalid path")?;
            let mode = match op {
                "-r" => libc::R_OK,
                "-w" => libc::W_OK,
                _ => libc::X_OK,
            };
            return Ok(unsafe {
                libc::faccessat(libc::AT_FDCWD, path.as_ptr(), mode, libc::AT_EACCESS) == 0
            });
        }
        "-a" | "-e" | "-d" | "-f" | "-s" | "-b" | "-c" | "-p" | "-S" | "-O" | "-G" | "-u"
        | "-g" | "-k" | "-N" => {}
        _ => return Err(format!("{op}: unary operator expected").into()),
    }
    let Ok(meta) = fs::metadata(arg) else {
        return Ok(false);
    };
    Ok(match op {
        "-a" | "-e" => true,
        "-d" => meta.is_dir(),
        "-f" => meta.is_file(),
        "-N" => (meta.mtime(), meta.mtime_nsec()) > (meta.atime(), meta.atime_nsec()),
        "-s" => meta.len() != 0,
        "-b" => meta.file_type().is_block_device(),
        "-c" => meta.file_type().is_char_device(),
        "-p" => meta.file_type().is_fifo(),
        "-S" => meta.file_type().is_socket(),
        "-O" => meta.uid() == unsafe { libc::geteuid() },
        "-G" => meta.gid() == unsafe { libc::getegid() },
        "-u" => meta.mode() & 0o4000 != 0,
        "-g" => meta.mode() & 0o2000 != 0,
        _ => meta.mode() & 0o1000 != 0,
    })
}

pub fn times(session: &Session, args: &[String]) -> u8 {
    if let Some(flag) = args
        .first()
        .filter(|s| s.starts_with('-') && s.len() > 1 && *s != "--")
    {
        diagnostic!("times: {flag}: invalid option");
        return 2;
    }
    let decimal = session.numeric_locale().decimal;
    let mut out = stdout_for("times");
    for who in [libc::RUSAGE_SELF, libc::RUSAGE_CHILDREN] {
        let mut usage = std::mem::MaybeUninit::uninit();
        if unsafe { libc::getrusage(who, usage.as_mut_ptr()) } == -1 {
            return 1;
        }
        let usage = unsafe { usage.assume_init() };
        for (time, end) in [(usage.ru_utime, ' '), (usage.ru_stime, '\n')] {
            let millis = i128::from(time.tv_sec) * 1000 + (i128::from(time.tv_usec) + 500) / 1000;
            if write!(
                out,
                "{}m{}{decimal}{:03}s{end}",
                millis / 60_000,
                millis / 1000 % 60,
                millis % 1000
            )
            .is_err()
            {
                return 1;
            }
        }
    }
    u8::from(out.flush().is_err())
}
