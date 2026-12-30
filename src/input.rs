mod eval;
mod lookahead;
pub(crate) use eval::{EvalCache, TrapPrograms, builtin as eval_builtin, trap_text};
pub(crate) use lookahead::buffered_compound;
use lookahead::{file_group, whole_group};

use crate::execute::fd::PrivateFile;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Seek};
use std::os::fd::{AsFd, AsRawFd};

use crate::{Flow, Session, execute_program, parser};

thread_local! {
    // GNU's string reader maps DISCARD to failure. A compound child installs
    // its own recovery point, while a simple function stage inherits its caller's.
    static STRING_READER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn enter_string_reader() -> crate::ScopedCell<bool> {
    crate::ScopedCell::enter(&STRING_READER, true)
}

pub(crate) fn enter_compound_child() {
    STRING_READER.set(false);
}

pub(crate) fn discard_input(session: &Session, status: u8) -> Flow {
    if STRING_READER.get() {
        if session.subshell_depth != 0 {
            return Flow::Unwind(1);
        }
        Flow::NextInput(1)
    } else {
        Flow::NextInput(status)
    }
}

// Append at most one read to an already reserved buffer.
pub(crate) fn read_spare(
    file: &impl AsRawFd,
    output: &mut Vec<u8>,
    limit: usize,
) -> io::Result<usize> {
    let tail = output.spare_capacity_mut();
    let count = tail.len().min(limit);
    debug_assert_ne!(count, 0);
    loop {
        // The kernel initializes only the returned prefix of this writable allocation.
        let n = unsafe { libc::read(file.as_raw_fd(), tail.as_mut_ptr().cast(), count) };
        if n >= 0 {
            unsafe { output.set_len(output.len() + n as usize) };
            return Ok(n as usize);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted || crate::traps::ending_signal().is_some() {
            return Err(error);
        }
    }
}

// External commands inherit fd 0. Any unread text buffered by the shell must
// still be available to a child which reads stdin (for example, "cat\n...").
pub fn stdin_script(session: &mut Session, check: bool, status: u8) -> Flow {
    match stdin_reader() {
        Ok((reader, shared_offset)) => run(
            session,
            reader,
            shared_offset,
            true,
            InputExtent::Stream,
            (status, 1),
            check,
        ),
        Err(e) => error(e, 1),
    }
}

fn stdin_reader() -> io::Result<(BufReader<PrivateFile>, bool)> {
    let mut file = PrivateFile::duplicate(io::stdin().as_fd())?;
    let seekable = file.stream_position().is_ok();
    let reader = if seekable {
        BufReader::new(file)
    } else {
        BufReader::with_capacity(1, file)
    };
    Ok((reader, seekable))
}

pub(crate) fn executable_header(bytes: &[u8]) -> bool {
    // Like GNU Bash, treat a NUL on the first line, within the first 80 bytes,
    // as binary data. A device such as /dev/zero has no line to wait for.
    let sample = &bytes[..bytes.len().min(80)];
    let line = memchr::memchr(b'\n', sample).map_or(sample, |end| &sample[..end]);
    line.contains(&0)
        || matches!(
            bytes.get(..4),
            Some(
                b"\x7fELF"
                    | b"\xcf\xfa\xed\xfe"
                    | b"\xfe\xed\xfa\xcf"
                    | b"\xce\xfa\xed\xfe"
                    | b"\xfe\xed\xfa\xce"
                    | b"\xca\xfe\xba\xbe"
                    | b"\xca\xfe\xba\xbf"
                    | b"\xbe\xba\xfe\xca"
                    | b"\xbf\xba\xfe\xca"
            )
        )
}

// Syntax checks have no effects between commands. Only the parser can
// confirm a batch boundary. Retry incomplete commands with more input.
fn check_file(file: &File, len: usize, session: &Session) -> bool {
    let warnings = parser::ReadWarnings::begin();
    const BLOCK: usize = 128 * 1024;
    let _pages = crate::TransientPages::enter(true);
    let mut bytes = Vec::with_capacity(BLOCK.min(len + 1));
    let mut remaining = len;
    let mut line = 1;
    loop {
        let n = (remaining + 1).min(bytes.len().max(BLOCK));
        bytes.reserve_exact(n);
        if read_spare(file, &mut bytes, n).ok() != Some(n.min(remaining))
            || line == 1 && executable_header(&bytes)
        {
            return false;
        }
        let last = n > remaining;
        remaining = remaining.saturating_sub(n);
        let size = if last {
            bytes.len()
        } else {
            memchr::memrchr(b'\n', &bytes).map_or(0, |i| i + 1)
        };
        let Ok(source) = std::str::from_utf8(&bytes[..size]) else {
            return false;
        };
        let end = parser::check_prefix(source, session, line);
        if last {
            if end != size || warnings.pending() {
                return false;
            }
            return true;
        }
        line += memchr::memchr_iter(b'\n', &bytes[..end]).count();
        bytes.drain(..end);
    }
}

pub fn file_script(
    session: &mut Session,
    mut file: File,
    metadata: Option<std::fs::Metadata>,
    status: u8,
    check: bool,
    caller_args: Option<&crate::session::Positional>,
) -> Flow {
    let observe_input = |session: &Session| {
        if session.source_depth != 0 && session.function_depth == 0 {
            session.debug_base.get_or_init(|| {
                caller_args
                    .unwrap_or(&session.positional)
                    .as_slice()
                    .to_vec()
            });
        }
    };
    let metadata = metadata.or_else(|| file.metadata().ok());
    if metadata.as_ref().is_some_and(|m| m.is_dir()) {
        return error(
            "cannot run a directory as a script",
            if session.source_depth == 0 { 126 } else { 1 },
        );
    }
    // A sourced /dev/fd on Darwin can share a seek position with its caller.
    // The whole-file readers start at zero; stream from any other offset.
    let metadata = metadata.filter(|_| file.stream_position().is_ok_and(|pos| pos == 0));
    if let Some(meta) = &metadata
        && !session.verbose
        && meta.is_file()
        && (session.source_depth > 0 && (1..128 * 1024).contains(&meta.len())
            || check && (8192..=2 * 1024 * 1024).contains(&meta.len()))
    {
        // This regular script starts at offset zero. Read one byte beyond
        // the advertised length so a changed file still takes the stream path.
        let len = meta.len() as usize;
        if check && !session.onecmd && !session.reads_aliases() {
            if check_file(&file, len, session) {
                observe_input(session);
                return Flow::Continue(0);
            }
            if let Err(e) = file.rewind() {
                return error(e, 1);
            }
        }
        // The text stays borrowed while the sourced file runs. A buffer sized
        // for the file avoids retaining a fixed stack array in every caller.
        let mut bytes = {
            let _pages = crate::TransientPages::buffer(len + 1);
            Vec::with_capacity(len + 1)
        };
        if let Ok(n) = read_spare(&file, &mut bytes, len + 1)
            && n == len
            && n != 0
        {
            if executable_header(&bytes) {
                let _ = file.rewind();
                return error("cannot execute binary file", 126);
            }
            if let Ok(source) = std::str::from_utf8(&bytes) {
                // read_spare has already advanced the shared open file offset.
                drop(file);
                observe_input(session);
                return text(session, source, status, false, check, None);
            }
        }
        // The file changed, a read failed or text needs the stream decoder.
        // Replay the bytes from the same position as the original reader.
        if let Err(e) = file.rewind() {
            return error(e, 1);
        }
    }
    if let Some(meta) = &metadata
        && !session.verbose
        && (session.source_depth != 0 || !session.history_enabled)
        && let Some((program, end, next_line)) = file_group(session, &file, meta)
    {
        let mut file = match PrivateFile::new(file) {
            Ok(file) => file,
            Err(e) => return error(e, 1),
        };
        if let Err(e) = file.seek(io::SeekFrom::Start(end)) {
            return error(e, 1);
        }
        // A whole-file read advances any duplicate descriptor to EOF before
        // execution. Keep the unread footer in the reader across the group.
        let footer = (meta.len() - end) as usize;
        let mut reader = BufReader::with_capacity(footer.max(8192), file);
        if footer != 0
            && let Err(e) = reader.fill_buf()
        {
            return error(e, 1);
        }
        observe_input(session);
        let flow = if check {
            Flow::Continue(0)
        } else {
            let result = execute_program(session, program, status, false);
            session.command_number += usize::from(session.source_depth == 0);
            match result.finish_input_unit() {
                Flow::Unwind(code) if session.source_depth == 0 => Flow::Continue(code),
                flow => flow,
            }
        };
        if let Flow::Continue(code) = flow
            && !(session.onecmd && session.source_depth == 0 && session.function_depth == 0)
        {
            // A sourced command can seek through another descriptor for this
            // open file. Only read beyond the snapshot when new bytes exist.
            let resume = end + reader.buffer().len() as u64;
            let extent = if reader.get_ref().metadata().is_ok_and(|m| m.len() > resume) {
                if let Err(e) = reader.get_mut().seek(io::SeekFrom::Start(resume)) {
                    return error(e, 1);
                }
                InputExtent::Stream
            } else if !reader.buffer().is_empty() {
                InputExtent::Buffered
            } else {
                return flow;
            };
            return run(
                session,
                reader,
                false,
                false,
                extent,
                (code, next_line),
                check,
            );
        }
        return flow;
    }
    // Keep large compound commands in view across the usual 8 KiB boundary.
    // Verbose mode must still report each line as it is read.
    let extent = metadata.filter(|m| m.is_file()).map(|meta| {
        use std::os::unix::fs::MetadataExt;
        // On Darwin, stat of /dev/fd/N (also through a symlink) names devfs,
        // while fstat names the backing file. A duplicate can observe refills.
        let named = meta.len() > 128 * 1024
            && session.source_names.last().is_some_and(|name| {
                std::fs::metadata(name.as_ref())
                    .is_ok_and(|path| (path.dev(), path.ino()) == (meta.dev(), meta.ino()))
            });
        (meta.len(), named)
    });
    let file_len = extent.map(|(len, _)| len);
    let capacity = file_len.unwrap_or(8192).clamp(8192, 128 * 1024) as usize;
    match PrivateFile::new(file) {
        Ok(file) => {
            let mut reader = {
                let _pages = crate::TransientPages::buffer(capacity);
                BufReader::with_capacity(capacity, file)
            };
            if file_len.is_none()
                && let Err(e) = wait_for_stream(session, reader.get_ref().as_raw_fd())
                && crate::traps::terminating_signal().is_none()
            {
                return error(e, 1);
            }
            if crate::traps::terminating_signal().is_some() {
                return Flow::Unwind(1);
            }
            // Reuse the parser's first read. Binary images need no line scan.
            if let Ok(bytes) = reader.fill_buf() {
                if executable_header(bytes) {
                    return error("cannot execute binary file", 126);
                }
                if !bytes.is_empty() {
                    observe_input(session);
                }
            }
            if crate::traps::terminating_signal().is_some() {
                return Flow::Unwind(1);
            }
            run(
                session,
                reader,
                false,
                false,
                extent.map_or(InputExtent::Stream, |(len, named)| InputExtent::File {
                    len,
                    named,
                }),
                (status, 1),
                check,
            )
        }
        Err(e) => error(e, 1),
    }
}

fn error(message: impl std::fmt::Display, status: u8) -> Flow {
    diagnostic!("{message}");
    Flow::Continue(status)
}

fn syntax_error(session: &Session, problem: parser::Error, first_line: usize) -> Flow {
    let flow = if first_line == 1
        && !session.command_string
        && !session.stdin_script
        && session.source_depth == 0
        && matches!(problem, parser::Error::NulByte)
    {
        Flow::Exit(126)
    } else if let parser::Error::ArrayToken(status) = problem
        && !session.exit_on_error()
    {
        if session.posix && !session.interactive {
            Flow::Exit(status)
        } else {
            Flow::Continue(status)
        }
    } else if session.posix && !session.interactive {
        Flow::Exit(2)
    } else {
        Flow::Continue(2)
    };
    let (line, message) = match &problem {
        parser::Error::Syntax {
            line,
            near,
            message,
        } => {
            let text = near.as_ref().map_or_else(
                || (*message).into(),
                |token| std::borrow::Cow::Owned(format!("{message} near {token:?}")),
            );
            (*line, text)
        }
        _ => (first_line, std::borrow::Cow::Borrowed(problem.message())),
    };
    if let Some(prefix) = session.diagnostic_prefix(|| line) {
        stderr_line!("{prefix}{message}");
    } else if session.source_depth > 0
        && let Some(path) = session.source_names.last()
    {
        diagnostic!("{path}: line {line}: {message}");
    } else if !session.command_string && !session.stdin_script && !session.interactive {
        stderr_line!("{}: line {line}: {message}", session.arg0);
    } else if matches!(problem, parser::Error::Syntax { .. }) {
        diagnostic!("line {line}: {message}");
    } else {
        diagnostic!("{message}");
    }
    flow
}

fn blank_or_comment(line: &str, session: &Session) -> bool {
    let first = line.trim_start_matches([' ', '\t']);
    first.is_empty()
        || first == "\n"
        || first.starts_with('#')
            && session.read_comments()
            && !first.trim_end_matches('\n').contains(['\n', '\0'])
}

fn history_input<'a>(
    session: &mut Session,
    text: &'a str,
    quote: Option<char>,
    record: bool,
) -> Option<std::borrow::Cow<'a, str>> {
    let event = match crate::history::expand::expand_line(session, text, quote, None) {
        Ok(event) => event,
        Err(error) => {
            diagnostic!("{error}");
            return None;
        }
    };
    if matches!(event.text, std::borrow::Cow::Owned(_)) {
        stderr_text!("{}", event.text);
        if !event.text.ends_with('\n') {
            stderr_line!();
        }
    }
    if event.print {
        if record && session.begin_history_line(&event.text) {
            if session.interactive && !session.history_deferred() {
                session.persist_current_history(session.get("PWD").as_deref(), 0, None);
            }
            session.finish_history_line();
        }
        return None;
    }
    Some(event.text)
}

// Only use a stored scalar as the source. Dynamic parameters, namerefs,
// arrays, unset variables and arithmetic run through ordinary expansion.
fn assign_buffered_scalar(session: &mut Session, command: &str, scratch: &mut String) -> bool {
    if let Some((name, value)) = parser::plain_assignment(command) {
        return session.assign_existing_literal(name, value);
    }
    let Some((target, source)) = command.split_once("=$") else {
        return false;
    };
    if !crate::word::is_identifier(target) || !crate::word::is_identifier(source) {
        return false;
    }
    let Some(value) = session.stored_scalar(source) else {
        return false;
    };
    crate::session::copy_text(scratch, value);
    let assigned = session.assign_existing_literal(target, scratch);
    if scratch.capacity() > 64 * 1024 {
        *scratch = String::new();
    }
    assigned
}

// A single assignment cannot close the surrounding body. Recognize the
// common fully double-quoted value with simple parameter names without
// allocating a second syntax tree for that line.
fn independent_assignment(line: &str) -> bool {
    let Some((name, value)) = line.trim_matches([' ', '\t', '\n']).split_once('=') else {
        return false;
    };
    if !crate::word::is_identifier(name) {
        return false;
    }
    let Some(mut rest) = value.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return false;
    };
    loop {
        let Some(i) = rest.find(['$', '"', '\\', '`', '\0', '\n']) else {
            return true;
        };
        let Some(tail) = rest[i..].strip_prefix('$').and_then(after_braced_name) else {
            return false;
        };
        rest = tail;
    }
}

fn after_braced_name(text: &str) -> Option<&str> {
    let (name, tail) = text.strip_prefix('{')?.split_once('}')?;
    crate::word::is_identifier(name).then_some(tail)
}

// A dollar sign before a continued newline can introduce a substitution
// on this line. Only the full parser knows where the enclosing quote ends.
pub(crate) fn joined_quote(
    reason: Option<parser::Incomplete>,
    preceding: &[u8],
    line: &str,
) -> bool {
    if !matches!(reason, Some(parser::Incomplete::DoubleQuote)) || !preceding.ends_with(b"\\\n") {
        return false;
    }
    // Leading dollars can pair differently across the join. Only a nested
    // opener after them can change the quote context. History expansion
    // can also insert several continued lines at once.
    let mut next = line.trim_start_matches("\\\n");
    while let Some(tail) = next.strip_prefix('$') {
        next = tail.trim_start_matches("\\\n");
    }
    if !next.starts_with(['(', '{', '[']) || after_braced_name(next).is_some() {
        return false;
    }
    // Inspect the chain of empty continuations just once, at the opener.
    let mut rest = preceding;
    while let Some(prefix) = rest.strip_suffix(b"\\\n") {
        rest = prefix;
    }
    let Some(before) = rest.strip_suffix(b"$") else {
        return false;
    };
    // An escaped dollar cannot introduce a substitution.
    before
        .iter()
        .rev()
        .take_while(|&&b| b == b'\\')
        .count()
        .is_multiple_of(2)
}

// After the parser identifies an open delimiter, ordinary physical lines
// cannot finish it. Retry on syntax, NUL, heredocs and history expansion.
pub(crate) fn still_open(
    reason: Option<parser::Incomplete>,
    text: &str,
    session: &Session,
) -> bool {
    use parser::Incomplete::*;
    if !matches!(reason, Some(SingleQuote | DoubleQuote))
        && session.reads_aliases()
        && session.aliases.may_occur(text)
    {
        return false;
    }
    let line = text.as_bytes();
    let plain = |b: &u8| !b.is_ascii() || b.is_ascii_alphanumeric() || b" _-+:./=,\t\n".contains(b);
    match reason {
        Some(CompoundEnd(close, _)) => {
            // A complete, independent command with no outer terminator can only
            // extend the pending body. Never defer quotes, here-docs or syntax errors.
            if close == "esac" {
                // A case pattern is a different grammar from a command. Require
                // a complete arm, so the real esac stays with the outer parser.
                let end = text.trim_end();
                if !(end.ends_with(";;") || end.ends_with(";&")) {
                    return false;
                }
                let arm = format!("case x in\n{text}\nesac");
                if !text.contains("esac") {
                    return parser::validate_tail(&arm, session, 1, false);
                }
                // A nested case may close on the pattern line. Reject an
                // outer esac followed by a separate unfinished case.
                let _warnings = parser::ReadWarnings::begin();
                parser::session_source_at(&arm, false, session, 1).is_ok_and(|program| {
                    program.len() == 1 && matches!(program[0].command, parser::Command::Case(_))
                })
            } else {
                // A reserved opener or a pending here-document needs the
                // fragment parser anyway. Do not parse that line twice.
                let first = text.trim_start_matches([' ', '\t']);
                if first.starts_with("if ")
                    || first.starts_with("for ")
                    || first.starts_with("case ")
                    || first.starts_with("elif ")
                    || first.starts_with("else ")
                    || first == "else\n"
                    || first.contains("<<")
                    || first == "fi\n"
                {
                    return false;
                }
                independent_assignment(text)
                    || self_contained_words(line)
                    || parser::validate_tail(text, session, 1, false)
            }
        }
        Some(SingleQuote) => memchr::memchr2(b'\'', 0, line).is_none(),
        Some(DoubleQuote) => {
            // Simple parameters cannot close a quote. For nested expansions,
            // check this physical line before reparsing the growing prefix.
            let mut bytes = line.iter();
            while let Some(&byte) = bytes.next() {
                if matches!(byte, b'"' | 0) || byte == b'\\' && bytes.next().is_none_or(|&b| b == 0)
                {
                    return false;
                }
                if byte == b'$'
                    && bytes.as_slice().first() == Some(&b'{')
                    && let Some(tail) = after_braced_name(&text[text.len() - bytes.len()..])
                {
                    bytes = tail.as_bytes().iter();
                    continue;
                }
                if byte == b'`'
                    || byte == b'$' && matches!(bytes.as_slice().first(), Some(b'(' | b'{' | b'['))
                {
                    return parser::double_quote_line(text, session);
                }
            }
            true
        }
        Some(Message("line continuation")) => line.strip_suffix(b"\\\n").is_some_and(|s| {
            let words = s.trim_ascii_start();
            let tail = words
                .strip_prefix(b"&&")
                .or_else(|| words.strip_prefix(b"||"))
                .unwrap_or(words);
            tail.iter().all(plain) || self_contained_words(tail)
        }),
        Some(
            Message(
                "unfinished array assignment"
                | "unterminated arithmetic expression"
                | "unterminated command substitution"
                | "unterminated parameter expansion",
            )
            | Subshell,
        ) => {
            (line.iter().all(plain)
                || self_contained_words(line)
                || matches!(reason, Some(Message("unterminated parameter expansion")))
                    && parser::parameter_line(text, session))
                && !matches!(
                    line.trim_ascii().split(|b| b.is_ascii_whitespace()).next(),
                    Some(b"then" | b"else" | b"elif" | b"fi" | b"do" | b"done" | b"esac" | b"in")
                )
        }
        Some(Message("expected a command after operator")) => {
            let tail = text.trim_end_matches([' ', '\t', '\n']);
            (tail.ends_with("&&") || tail.ends_with("||"))
                && parser::validate_tail(&format!("{text}:"), session, 1, false)
        }
        _ => false,
    }
}

// Words on one physical line that cannot open or close any construct: quotes
// close on the line, parameters are plain names, and there are no comments,
// operators, substitutions, here-documents or history designators. Such a line
// leaves an open continuation, array, substitution or subshell open, so the
// growing prefix need not be parsed again for it.
fn self_contained_words(line: &[u8]) -> bool {
    let name = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let first = line
        .trim_ascii_start()
        .split(|b| b.is_ascii_whitespace())
        .next()
        .unwrap_or_default();
    if std::str::from_utf8(first).is_ok_and(|word| word == "]]" || crate::parser::reserved(word)) {
        return false;
    }
    let mut i = 0;
    // A simple `$name`, `$1`, `$@` or `${name}` starting at line[i] == b'$'.
    let parameter = |i: usize| -> Option<usize> {
        match line.get(i + 1)? {
            b'{' => {
                let end = i + 2 + line[i + 2..].iter().take_while(|&&b| name(b)).count();
                (end > i + 2 && line.get(end) == Some(&b'}')).then_some(end + 1)
            }
            b'@' | b'*' | b'#' | b'?' | b'$' => Some(i + 2),
            &b if name(b) => Some(i + 1 + line[i + 1..].iter().take_while(|&&b| name(b)).count()),
            _ => None,
        }
    };
    while i < line.len() {
        match line[i] {
            b'\\' | b'`' | b'#' | b'!' | b';' | b'(' | b')' | b'{' | b'}' | 0 => return false,
            // Lists and redirections need the grammar of the enclosing construct.
            b'&' | b'|' | b'<' | b'>' => return false,
            b'\'' => match memchr::memchr(b'\'', &line[i + 1..]) {
                Some(end) => i += end + 2,
                None => return false,
            },
            b'"' => {
                i += 1;
                loop {
                    match line.get(i) {
                        None | Some(b'\\' | b'`' | b'!' | 0) => return false,
                        Some(b'"') => break,
                        Some(b'$') => match parameter(i) {
                            Some(end) => i = end,
                            None if matches!(
                                line.get(i + 1),
                                Some(b'(' | b'{' | b'[' | b'\'' | b'"')
                            ) =>
                            {
                                return false;
                            }
                            None => i += 1,
                        },
                        Some(_) => i += 1,
                    }
                }
                i += 1;
            }
            b'$' => match parameter(i) {
                Some(end) => i = end,
                None => return false,
            },
            _ => i += 1,
        }
    }
    true
}

// Once the outer parser requests a compound terminator, complete independent
// body fragments cannot finish that command. Retain just an unfinished inner
// fragment for validation on the following line. The parser validates the
// original physical input before executing it.
#[derive(Default)]
struct BodyFragment {
    text: String,
    inner: Option<parser::Incomplete>,
    here: Option<parser::HereDocHint>,
    in_case_arm: bool,
    elif: bool,
    short_header: Option<ShortHeader>,
    nested: Option<Box<BodyFragment>>,
}

// Collecting the commands in parentheses costs a parse of each, which only a
// long command repays.
const LONG_GROUP: usize = 1024;

// A cheap test for lines that are certainly no complete command.
fn may_be_complete(line: &str) -> bool {
    let first = line.trim_start_matches([' ', '\t']);
    let word = first.split([' ', '\t', '\n', ';']).next();
    if matches!(
        word,
        Some(
            "if" | "then"
                | "elif"
                | "else"
                | "fi"
                | "for"
                | "while"
                | "until"
                | "select"
                | "do"
                | "done"
                | "case"
                | "esac"
                | "{"
                | "}"
        )
    ) {
        return false;
    }
    let (mut single, mut double, mut group) = (0, 0, 0);
    for byte in line.bytes() {
        match byte {
            b'\'' => single += 1,
            b'"' => double += 1,
            b'(' => group += 1,
            b')' => group -= 1,
            _ => {}
        }
    }
    single % 2 == 0 && double % 2 == 0 && group == 0 && !line.contains("<<")
}

enum ShortHeader {
    Other,
    Substitution { quoted: bool },
}

// Exact standalone headers cannot close their enclosing command. Record the
// pending delimiter and let the fragment parser check the original text.
fn body_opener(line: &str) -> Option<(parser::Incomplete, ShortHeader)> {
    use ShortHeader::{Other, Substitution};
    use parser::Incomplete::*;
    let header = line.trim_matches([' ', '\t', '\n']);
    if header == "(" {
        Some((Subshell, Other))
    } else if let Some((prefix, body)) = header.rsplit_once("$(") {
        // Earlier openers may be single-quoted literals. Independent
        // words on either side of the last opener cannot close
        // the substitution. The fragment parser checks the complete body.
        let quoted = prefix.ends_with('"');
        let prefix = prefix.strip_suffix('"').unwrap_or(prefix);
        if header.contains(['\n', '\0'])
            || !self_contained_words(prefix.as_bytes())
            || !self_contained_words(body.as_bytes())
        {
            return None;
        }
        Some((
            Message("unterminated command substitution"),
            Substitution { quoted },
        ))
    } else if let Some(name) = header.strip_suffix("=(") {
        crate::word::is_identifier(name.strip_suffix('+').unwrap_or(name))
            .then_some((Message("unfinished array assignment"), Other))
    } else if parser::opens_function(header) {
        Some((
            if header.ends_with('{') {
                CompoundEnd("}", 0)
            } else {
                Message("expected a function body")
            },
            Other,
        ))
    } else {
        None
    }
}

impl BodyFragment {
    // The most recent lexer result may belong to a fragment rather than
    // the whole command. Finished fragments retain no lexical context.
    fn history_context(&self) -> (bool, Option<char>) {
        let mut part = self;
        while let Some(next) = &part.nested {
            if next.text.is_empty() {
                break;
            }
            part = next;
        }
        (
            part.here.is_some(),
            part.inner
                .and_then(|reason| parser::Error::Incomplete(reason).pending_quote()),
        )
    }

    fn continues(
        &mut self,
        reason: &mut Option<parser::Incomplete>,
        // Bytes of the open command read before this line.
        before: usize,
        line: &str,
        session: &Session,
    ) -> bool {
        let more = self.extend(*reason, before, line, session, true);
        if more
            && let Some(parser::Incomplete::CompoundEnd("then", room)) = *reason
            && self.text.is_empty()
            && !blank_or_comment(line, session)
        {
            *reason = Some(parser::Incomplete::CompoundEnd("elif", room));
        }
        more
    }

    fn extend(
        &mut self,
        reason: Option<parser::Incomplete>,
        before: usize,
        line: &str,
        session: &Session,
        outer: bool,
    ) -> bool {
        let (close, room) = match reason {
            Some(parser::Incomplete::CompoundEnd(close, room)) => (close, room),
            // A complete command has balanced parentheses, so it cannot
            // supply the one that ends a subshell or substitution.
            Some(
                parser::Incomplete::Subshell
                | parser::Incomplete::Message("unterminated command substitution"),
            ) if before >= LONG_GROUP => (")", 0),
            _ => return still_open(reason, line, session),
        };
        if self.text.is_empty() {
            self.inner = None;
            self.in_case_arm = false;
            self.elif = false;
            self.short_header = None;
            self.nested = None;
            self.here = None;
            if before != 0
                && line.len() < room
                && close != "esac"
                && !session.reads_aliases()
                && let Some((reason, header)) = body_opener(line)
                // A small native stack can hit the parser's stack guard
                // before the syntax depth limit. Keep a full segment free.
                && crate::stack::has_parser_headroom()
            {
                self.short_header = Some(header);
                self.inner = Some(reason);
                self.text.push_str(line);
                return true;
            }
        }
        if self.text.is_empty()
            && (still_open(reason, line, session)
                || close == ")"
                    && may_be_complete(line)
                    && still_open(
                        Some(parser::Incomplete::CompoundEnd(close, 0)),
                        line,
                        session,
                    ))
        {
            return true;
        }
        if line.contains('\0') || session.reads_aliases() && session.aliases.may_occur(line) {
            self.text.clear();
            self.nested = None;
            self.here = None;
            return false;
        }
        let mut line = line;
        if self.text.is_empty() {
            let first = line.trim_start_matches([' ', '\t']);
            let word = first.split([' ', '\t', '\n', ';']).next();
            if close == "elif" && word == Some("elif") && before >= LONG_GROUP {
                // A real fi belongs to the caller. Keep the synthetic header
                // only until the first complete command of this branch.
                self.elif = true;
                line = &first[2..]; // Read elif as an independent if.
            } else if !matches!(
                word,
                Some("if" | "for" | "while" | "until" | "case" | "select" | "{")
            ) && !first.contains("<<")
                && close != "esac"
                // A conditional group can also start after a command.
                // Let the fragment parser verify the complete list.
                && !first.trim_ascii_end().strip_suffix('{').is_some_and(|prefix| {
                    let prefix = prefix.trim_ascii_end();
                    prefix.ends_with("||") || prefix.ends_with("&&")
                })
            {
                return false;
            }
            if close == "esac" {
                self.text.push_str("case x in\n");
            }
        }
        // Lines of the fragment are parsed again and again. Give up before that
        // costs more than a small part of one parse of the whole command.
        let branch = self.elif;
        // Each nested level needs at least one input byte without aliases.
        // Return to the outer parser before it can hit the nesting limit.
        // This also bounds prefix reparsing inside a long subshell.
        if self.short_header.is_some() && self.text.len() + line.len() >= room
            || (close == ")" || branch)
                && ((self.text.len() + line.len()).saturating_pow(2) > before
                    || self.here.as_ref().is_some_and(|h| h.may_close_group(line)))
        {
            self.text.clear();
            self.here = None;
            return false;
        }
        // Only the line immediately after the validated opener can
        // complete this two-line shortcut. Keep the depth check above
        // active for longer fragments, even after a failed match.
        if let Some(ShortHeader::Substitution { quoted }) = self.short_header {
            self.short_header = Some(ShortHeader::Other);
            if let Some(body) = line
                .trim_end_matches([' ', '\t', '\n'])
                .strip_suffix(if quoted { ")\"" } else { ")" })
                && self_contained_words(body.as_bytes())
            {
                self.text.clear();
                return true;
            }
        }
        self.text.push_str(line);
        if self
            .here
            .as_mut()
            .is_some_and(|hint| !hint.may_finish(line))
        {
            return true;
        }
        self.here = None;
        if !branch && close != "esac" && self.inner.is_some() {
            // Keep one inner fragment for large nested commands. A nested
            // header otherwise triggers a parse of the growing outer body.
            if outer
                && self.text.len() >= 4096
                && matches!(self.inner, Some(parser::Incomplete::CompoundEnd(..)))
            {
                if self
                    .nested
                    .get_or_insert_with(Default::default)
                    .extend(self.inner, 0, line, session, false)
                {
                    return true;
                }
                self.nested = None;
            } else if !joined_quote(
                self.inner,
                &self.text.as_bytes()[..self.text.len() - line.len()],
                line,
            ) && still_open(self.inner, line, session)
            {
                return true;
            }
        }
        if close == "esac"
            && self.in_case_arm
            && !line.contains("esac")
            && matches!(self.inner, Some(parser::Incomplete::CompoundEnd("esac", _)))
            && still_open(Some(parser::Incomplete::CompoundEnd("", 0)), line, session)
        {
            return true;
        }
        self.inner = None;
        if close == "esac" && line.contains("esac") {
            // A nested case may close inside an arm. Accept only a complete
            // arm, or a body that still needs its outer terminator.
            let end = line.trim_ascii();
            if before >= LONG_GROUP
                && matches!(end, "esac" | "esac;;" | "esac ;;" | "esac;&")
                && self.text.len().saturating_pow(2) <= before
            {
                let complete = end != "esac";
                let suffix = if complete { "\nesac" } else { "\n;;\nesac" };
                if parser::validate_tail(&format!("{}{suffix}", self.text), session, 1, false) {
                    if complete {
                        self.text.clear();
                    } else {
                        self.in_case_arm = true;
                        self.inner = Some(parser::Incomplete::CompoundEnd("esac", 0));
                    }
                    return true;
                }
            }
            self.text.clear();
            return false;
        }
        let mut candidate = self.text.as_str();
        let arm;
        let append_esac =
            close == "esac" && (line.trim_end().ends_with(";;") || line.trim_end().ends_with(";&"));
        if append_esac {
            arm = format!("{candidate}\nesac");
            candidate = &arm;
        }
        let _warnings = parser::ReadWarnings::begin();
        match parser::session_source_at(candidate, false, session, 1) {
            Ok(_) => {
                self.text.clear();
                // A real esac may span physical lines. Recheck the full command
                // before consuming another line that belongs to read.
                !branch && (close != "esac" || append_esac)
            }
            Err(parser::Error::HereDoc(hint)) => {
                // Only the outer input reader knows the rest of the source.
                if hint.in_substitution() {
                    self.text.clear();
                    return false;
                }
                self.here = Some(hint);
                true
            }
            Err(parser::Error::Incomplete(reason)) => {
                if branch
                    && matches!(reason, parser::Incomplete::CompoundEnd("elif", _))
                    && parser::validate_tail(&format!("{}\nfi", self.text), session, 1, false)
                {
                    self.text.clear();
                    return true;
                }
                if close == "esac"
                    && matches!(reason, parser::Incomplete::CompoundEnd("esac", _))
                    && !self.in_case_arm
                    && line.contains(')')
                    && parser::session_source_at(
                        &format!("{}\n;;\nesac", self.text),
                        false,
                        session,
                        1,
                    )
                    .is_ok()
                {
                    self.in_case_arm = true;
                }
                self.inner = Some(reason);
                true
            }
            Err(_) => {
                self.text.clear();
                false
            }
        }
    }
}

// An unaliased function header cannot execute before its compound body. Both
// readers can skip the first parse when they have buffered text to probe.
fn parse_prefix<P>(
    session: &mut Session,
    text: &str,
    probe: bool,
    parse: impl FnOnce(&mut Session) -> Result<P, parser::Error>,
) -> Result<P, parser::Error> {
    if probe && parser::opens_function(text) && !session.reads_aliases() {
        Err(parser::Error::unfinished_function())
    } else {
        parse(session)
    }
}

enum Parsed<P> {
    Execute(P),
    ReadMore,
    Skip,
    Failed(Flow),
}

// Both file and string inputs execute one complete unit at a time. The initial
// status is visible to the first command, but empty input returns success.
struct ScriptState {
    status: u8,
    ran: bool,
    history_quote: Option<char>,
    incomplete: Option<parser::Incomplete>,
    here_doc: Option<parser::HereDocHint>,
}

impl ScriptState {
    fn new(status: u8) -> Self {
        Self {
            status,
            ran: false,
            history_quote: None,
            incomplete: None,
            here_doc: None,
        }
    }

    fn record(&mut self, status: u8) {
        self.status = status;
        self.ran = true;
    }

    fn finish(self) -> Flow {
        Flow::Continue(if self.ran { self.status } else { 0 })
    }

    fn parsed<P: AsRef<[parser::Statement]>>(
        &mut self,
        result: Result<P, parser::Error>,
        more: bool,
        session: &mut Session,
        check: bool,
        line: usize,
    ) -> Parsed<P> {
        self.history_quote = result.as_ref().err().and_then(parser::Error::pending_quote);
        self.incomplete = match &result {
            Err(parser::Error::Incomplete(reason)) => Some(*reason),
            _ => None,
        };
        match result {
            Ok(p) if !check && !p.as_ref().is_empty() => Parsed::Execute(p),
            Ok(_) => Parsed::Skip,
            Err(parser::Error::HereDoc(hint)) if more => {
                self.here_doc = Some(hint);
                Parsed::ReadMore
            }
            Err(parser::Error::Incomplete(_)) if more => Parsed::ReadMore,
            Err(e @ parser::Error::ArrayToken(status @ 1))
                if !check && !session.posix && !session.exit_on_error() && !session.noexec =>
            {
                syntax_error(session, e, line);
                self.record(status);
                session.pipe_status.single(status);
                Parsed::Skip
            }
            Err(e) => Parsed::Failed(syntax_error(session, e, line)),
        }
    }
}

enum InputExtent {
    Stream,
    File { len: u64, named: bool },
    // The group already read all remaining bytes. Leave its shared FD alone.
    Buffered,
}

fn wait_for_stream(session: &mut Session, fd: std::os::fd::RawFd) -> io::Result<()> {
    while session.has_pending_children() {
        match session.wait_for_input(fd, None, false) {
            Err(e)
                if e.kind() == io::ErrorKind::Interrupted
                    && crate::traps::terminating_signal().is_none() => {}
            ready => return ready.map(|_| ()),
        }
    }
    Ok(())
}

fn stream_line(
    reader: &mut BufReader<PrivateFile>,
    input: &mut Vec<u8>,
    session: &mut Session,
) -> io::Result<usize> {
    let start = input.len();
    let fd = reader.get_ref().as_raw_fd();
    let wake = crate::traps::StreamChildWake::new(&mut session.traps);
    let mut queued = 0;
    let mut generation = wake.generation();
    while session.has_pending_children() {
        let current = wake.generation();
        if current != generation {
            session.jobs.poll_changes(&mut session.traps);
            session.substitutions.reap(&mut session.traps);
            generation = current;
            queued = 0;
        }
        if generation.is_none() && reader.buffer().is_empty() {
            wait_for_stream(session, fd)?;
        } else if queued == 0 && reader.buffer().is_empty() {
            let mut available: libc::c_int = 0;
            if unsafe { libc::ioctl(fd, libc::FIONREAD, &mut available) } == 0 && available > 0 {
                queued = available as usize;
            } else {
                wait_for_stream(session, fd)?;
            }
        }
        let bytes = match reader.fill_buf() {
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                queued = 0;
                wait_for_stream(session, fd)?;
                continue;
            }
            result => result?,
        };
        let end = memchr::memchr(b'\n', bytes);
        let n = end.map_or(bytes.len(), |i| i + 1);
        input.extend_from_slice(&bytes[..n]);
        queued = queued.saturating_sub(n);
        reader.consume(n);
        if end.is_some() || n == 0 {
            return Ok(input.len() - start);
        }
    }
    reader.read_until(b'\n', input).map(|_| input.len() - start)
}

fn run(
    session: &mut Session,
    mut reader: BufReader<PrivateFile>,
    mut shared_offset: bool,
    from_stdin: bool,
    extent: InputExtent,
    start: (u8, usize),
    check: bool,
) -> Flow {
    let mut assignment_value = String::new();
    let (status, mut base_line) = start;
    let mut input = Vec::new();
    let mut state = ScriptState::new(status);
    let mut fragment = BodyFragment::default();
    let mut immediate = false;
    if base_line > 1 {
        state.record(status);
    }
    loop {
        if input.is_empty() {
            immediate = false;
            fragment.text.clear();
            crate::session::trim_vec(&mut input);
            if matches!(extent, InputExtent::Stream)
                && let Some(command) = &mut session.current_command
            {
                command.compact_idle_source();
            }
            if fragment.text.capacity() > 64 * 1024 {
                fragment.text = String::new();
            }
        }
        let line_start = input.len();
        let read = if matches!(extent, InputExtent::Buffered) {
            let remaining = reader.buffer();
            let n = memchr::memchr(b'\n', remaining).map_or(remaining.len(), |i| i + 1);
            input.extend_from_slice(&remaining[..n]);
            reader.consume(n);
            Ok(n)
        } else if matches!(extent, InputExtent::Stream) && session.has_pending_children() {
            stream_line(&mut reader, &mut input, session)
        } else {
            reader.read_until(b'\n', &mut input)
        };
        let n = match read {
            Ok(n) => n,
            Err(_) if crate::traps::terminating_signal().is_some() => return Flow::Unwind(1),
            Err(e) => return error(e, 1),
        };
        if session.verbose && n != 0 {
            use std::io::Write;
            let _ = io::stderr().write_all(&input[line_start..]);
        }
        if n == 0 && input.is_empty() {
            break;
        }
        if n != 0
            && state.here_doc.is_none()
            && session.histexpand
            && session.history_enabled
            && session.source_depth == 0
        {
            let Ok(line) = std::str::from_utf8(&input[line_start..]) else {
                return error("expected UTF-8 command text", 2);
            };
            let (document, quote) = if fragment.text.is_empty() {
                (false, state.history_quote)
            } else {
                fragment.history_context()
            };
            // A physical line wholly inside a literal cannot expand an
            // event, even if it contains the current history character.
            if !document && (quote != Some('\'') || line.contains('\'')) {
                match history_input(session, line, quote, true) {
                    Some(std::borrow::Cow::Owned(replacement)) => {
                        input.truncate(line_start);
                        input.extend_from_slice(replacement.as_bytes());
                    }
                    None => {
                        input.truncate(line_start);
                        input.push(b'\n');
                    }
                    _ => {}
                }
            }
        }
        if let Some(incomplete) = state.incomplete
            && n != 0
        {
            let Ok(line) = std::str::from_utf8(&input[line_start..]) else {
                return error("expected UTF-8 command text", 2);
            };
            // Preserve the enclosing lexer context when history is active.
            // Synthetic branch headers do not carry that context.
            let before = if session.histexpand { 0 } else { line_start };
            if !joined_quote(state.incomplete, &input[..line_start], line)
                && fragment.continues(&mut state.incomplete, before, line, session)
                || matches!(incomplete, parser::Incomplete::Subshell)
                    && line.contains(')')
                    && !session.reads_aliases()
                    && parser::word_line(line, session)
            {
                continue;
            }
        }
        if let Some(hint) = &mut state.here_doc {
            let Ok(line) = std::str::from_utf8(&input[line_start..]) else {
                return error("expected UTF-8 command text", 2);
            };
            let compact = !from_stdin && hint.in_substitution() && hint.may_close_group(line);
            if n != 0 && !hint.may_finish(line) {
                continue;
            }
            if compact {
                let later = match extent {
                    InputExtent::Buffered => hint.exact_ahead(reader.buffer()),
                    InputExtent::File { .. } => reader.stream_position().and_then(|pos| {
                        let found = hint.exact_ahead(&mut reader);
                        reader.seek(io::SeekFrom::Start(pos))?;
                        found
                    }),
                    InputExtent::Stream => Ok(false),
                };
                match later {
                    Ok(true) => continue,
                    Err(e) => return error(e, 1),
                    Ok(false) => immediate = true,
                }
            }
            state.here_doc = None;
        }
        let Ok(text) = std::str::from_utf8(&input) else {
            return error("expected UTF-8 command text", 2);
        };
        // At a new physical line these tokens cannot open a command. Keep
        // accumulated compound commands, history expansion and NUL diagnostics.
        if line_start == 0 && n != 0 && blank_or_comment(text, session) {
            if !check && session.source_depth == 0 && session.begin_history_line(text) {
                session.finish_history_line();
            }
            base_line += text.bytes().filter(|&b| b == b'\n').count();
            input.clear();
            continue;
        }
        // A write to an existing plain scalar cannot run shell code or consume stdin.
        // Preserve read-ahead across those lines. The next observable command still
        // synchronizes the shared offset before any builtin, trap or child can read.
        if shared_offset
            && line_start == 0
            && !check
            && !session.noexec
            && !session.onecmd
            && !session.xtrace
            && !session.history_enabled
            && !session.traps.observes_commands()
            && crate::traps::pending().is_none()
            && session.coprocesses.is_empty()
            && session.jobs.is_empty()
            && let Some(command) = text.strip_suffix('\n')
            && (assign_buffered_scalar(session, command, &mut assignment_value)
                || matches!(command.trim_matches([' ', '\t']), ":" | "true")
                    && !session.reads_aliases()
                    && !session
                        .functions
                        .contains_key(command.trim_matches([' ', '\t']))
                    && !session
                        .disabled_builtins
                        .contains(command.trim_matches([' ', '\t'])))
        {
            let command_name = command.trim_matches([' ', '\t']);
            session.remember_argument(if matches!(command_name, ":" | "true") {
                command_name
            } else {
                ""
            });
            session.current_command = Some(parser::Location::label(command.into(), base_line));
            session.pipe_status.single(0);
            session.command_number += usize::from(session.source_depth == 0);
            session
                .substitutions
                .finish(session.substitutions.scope(), &mut session.traps);
            state.record(0);
            base_line += 1;
            input.clear();
            continue;
        }
        let buffered = line_start == 0
            && n != 0
            && !reader.buffer().is_empty()
            && !session.verbose
            && (!shared_offset || !session.reads_aliases());
        let mut result = parse_prefix(session, text, buffered, |s| {
            let _shared = crate::ScopedCell::enter(&parser::SHARED_INPUT, from_stdin);
            let _compact = crate::ScopedCell::enter(&parser::CONFIRMED_COMPACT, immediate);
            parser::session_source_at(text, n == 0, s, base_line)
        });
        // A large compound can start near the end of a read buffer. After
        // refilling, retry lookahead at geometrically spaced prefix sizes.
        let retry = line_start >= 1024
            && line_start.ilog2() != input.len().ilog2()
            && !shared_offset
            && !session.verbose
            && n != 0;
        if (buffered || retry)
            && (session.source_depth > 0 || !session.history_enabled)
            && matches!(result, Err(parser::Error::Incomplete(_)))
        {
            // A speculative parse must close a compact here-document at
            // the same point as the ordinary reader, before a following read.
            let _shared = crate::ScopedCell::enter(&parser::SHARED_INPUT, from_stdin);
            // Refill a short window only when the regular file still has data.
            // This avoids reparsing the entire old window one line at a time.
            if retry
                && reader.buffer().len() < reader.capacity() / 2
                && let InputExtent::File { len, .. } = extent
                && let Ok(pos) = reader.stream_position()
                && pos.saturating_add(reader.buffer().len() as u64) < len
                && reader.seek(io::SeekFrom::Start(pos)).is_ok()
                && let Err(e) = reader.fill_buf()
            {
                return error(e, 1);
            }
            let parse = |size| {
                lookahead::parse_buffered(text, &reader.buffer()[..size], session, base_line)
            };
            let batch = if !from_stdin
                && !session.onecmd
                && !session.history_enabled
                && session.readonly_functions.is_empty()
                && !session.posix
            {
                lookahead::function_run(text, reader.buffer(), session, parse)
            } else {
                None
            };
            let extra_commands = batch
                .as_ref()
                .map_or(0, |(program, _, _)| program.len() - 1);
            if let Ok((program, consumed, lines)) = batch.map(Ok).unwrap_or_else(|| {
                buffered_compound(text, reader.buffer(), false, session.reads_aliases(), parse)
            }) {
                if !check && session.source_depth == 0 {
                    session.command_number += extra_commands;
                }
                reader.consume(consumed);
                base_line += lines;
                result = Ok(program);
            } else if line_start == 0
                && let InputExtent::File { len, named: true } = extent
            {
                match lookahead::file_compound(&mut reader, text, session, base_line, len) {
                    Ok(Some((program, lines))) => {
                        base_line += lines;
                        result = Ok(program);
                    }
                    Ok(None) => {}
                    Err(e) => return error(e, 1),
                }
            } else if shared_offset
                && line_start == 0
                && matches!(
                    result,
                    Err(parser::Error::Incomplete(parser::Incomplete::CompoundEnd(
                        ..
                    )))
                )
                && !session.reads_aliases()
                && let Some((program, lines)) =
                    lookahead::shared_compound(&mut reader, text, session, base_line)
            {
                base_line += lines;
                result = Ok(program);
            }
        }
        match state.parsed(result, n != 0, session, check, base_line) {
            Parsed::ReadMore => continue,
            Parsed::Skip => {}
            Parsed::Failed(flow) => return flow,
            Parsed::Execute(program) => {
                if shared_offset && !reader.buffer().is_empty() {
                    // Unlike stream_position(), this discards the read-ahead buffer.
                    #[allow(clippy::seek_from_current)]
                    if let Err(e) = reader.seek(io::SeekFrom::Current(0)) {
                        return error(e, 1);
                    }
                }
                let remember = session.source_depth == 0 && session.begin_history_line(text);
                let flow = execute_program(session, program, state.status, false);
                // A permanent redirect can change fd 0 from a regular file to a
                // pipe or the reverse. Named scripts keep their private reader.
                if from_stdin && std::mem::take(&mut session.stdin_replaced) {
                    match stdin_reader() {
                        Ok(next) => (reader, shared_offset) = next,
                        Err(e) if e.raw_os_error() == Some(libc::EBADF) => return flow,
                        Err(e) => return error(e, 1),
                    }
                }
                session.command_number += usize::from(session.source_depth == 0);
                if remember {
                    session.finish_history_line();
                }
                if session.onecmd && session.source_depth == 0 && session.function_depth == 0 {
                    return flow;
                }
                match flow.finish_input_unit() {
                    Flow::Unwind(code) if session.source_depth == 0 => state.record(code),
                    Flow::Continue(code) => state.record(code),
                    other => return other,
                }
            }
        }
        base_line += text.bytes().filter(|&b| b == b'\n').count();
        input.clear();
        if n == 0 {
            break;
        }
    }
    state.finish()
}

// A syntax error on a later physical line must not undo an already executed
// complete command. Keep borrowed slices on the -c path.
pub fn text(
    session: &mut Session,
    source: &str,
    status: u8,
    tail: bool,
    check: bool,
    eval_line: Option<usize>,
) -> Flow {
    text_units(
        session,
        source,
        status,
        tail,
        check,
        TextMode::Eval(eval_line),
    )
}

pub(crate) fn backquote_text(
    session: &mut Session,
    source: &str,
    mut status: u8,
    mut line: usize,
) -> Flow {
    let mut aliases = parser::BackquoteAliases::default();
    let mut text = std::borrow::Cow::Borrowed(source);
    loop {
        let flow = text_units(
            session,
            &text,
            status,
            false,
            false,
            TextMode::Backquote(line, &mut aliases),
        );
        let Some((next, first)) = aliases.next.take() else {
            return flow;
        };
        let Flow::Continue(code) = flow else {
            return flow;
        };
        text = std::borrow::Cow::Owned(next);
        status = code;
        line = first;
    }
}

enum TextMode<'a> {
    Eval(Option<usize>),
    Backquote(usize, &'a mut parser::BackquoteAliases),
    Replay { record: bool },
}

pub(crate) fn replay_text(session: &mut Session, source: &str, status: u8, record: bool) -> Flow {
    if crate::stack_budget_exceeded() {
        diagnostic!("command nesting limit exceeded");
        return Flow::Unwind(1);
    }
    text_units(
        session,
        source,
        status,
        false,
        false,
        TextMode::Replay { record },
    )
}

fn text_units(
    session: &mut Session,
    source: &str,
    status: u8,
    tail: bool,
    check: bool,
    mode: TextMode<'_>,
) -> Flow {
    let replay = matches!(mode, TextMode::Replay { .. });
    let excluded = matches!(mode, TextMode::Replay { record: false });
    let (eval_line, mut backquote) = match mode {
        TextMode::Eval(line) => (line, None),
        TextMode::Backquote(line, aliases) => (Some(line), Some(aliases)),
        TextMode::Replay { .. } => (None, None),
    };
    let _reader = enter_string_reader();
    let mut first_line = eval_line.unwrap_or(1);
    let mut source = source;
    let mut state = ScriptState::new(status);
    if !(replay
        || session.verbose
        || session.history_enabled
        || session.histexpand
        || backquote.is_some() && session.reads_aliases())
        && let Some((program, end)) = whole_group(session, source, first_line)
    {
        let last = end == source.len();
        if tail && session.command_string {
            session.command_string_at_end = last;
        }
        let flow = if check {
            Flow::Continue(0)
        } else {
            let result = execute_program(session, program, status, tail && last);
            session.command_number += usize::from(tail && !session.interactive);
            result.finish_input_unit()
        };
        match flow {
            Flow::Continue(code) if !last => state.record(code),
            other => return other,
        }
        first_line += memchr::memchr_iter(b'\n', &source.as_bytes()[..end]).count();
        source = &source[end..];
    }
    let mut start = 0;
    let mut end = 0;
    let mut base_line = first_line;
    let mut line_number = first_line - 1;
    // Successful lookahead consumes a command. Across misses, allow one
    // additional traversal of the source beyond the ordinary per-command window.
    const WINDOW: usize = 8192;
    let mut scan_budget = source.len();
    let replay_markers = replay && source.contains(['!', '^']);
    let mut check_tail = check && !session.verbose && source.len() <= 1024 * 1024;
    let mut edited: Option<String> = None;
    let mut fragment = BodyFragment::default();
    let mut immediate = false;
    let mut lines = source.split_inclusive('\n');
    while let Some(line) = lines.next() {
        line_number += 1;
        if session.verbose {
            if line.ends_with('\n') {
                stderr_text!("{line}");
            } else {
                stderr_line!("{line}");
            }
        }
        let new_command = start == end;
        if new_command {
            immediate = false;
            fragment.text.clear();
        }
        end += line.len();
        let mut last = end == source.len();
        let expand_history = (tail
            || replay
                && session.interactive
                && (replay_markers || session.scalar_setting("histchars").is_some()))
            && session.histexpand
            && session.history_enabled
            && (!session.command_string || session.command_history_expansion);
        if expand_history && state.here_doc.is_none() {
            match history_input(session, line, state.history_quote, !excluded) {
                Some(std::borrow::Cow::Borrowed(_)) => {
                    if let Some(edited) = &mut edited {
                        edited.push_str(line);
                    }
                }
                changed => edited
                    .get_or_insert_with(|| source[start..end - line.len()].to_owned())
                    .push_str(changed.as_deref().unwrap_or("\n")),
            }
        } else if let Some(edited) = &mut edited {
            edited.push_str(line);
        }
        if !last
            && !expand_history
            && !joined_quote(
                state.incomplete,
                &source.as_bytes()[start..end - line.len()],
                line,
            )
            && fragment.continues(
                &mut state.incomplete,
                end - line.len() - start,
                line,
                session,
            )
        {
            continue;
        }
        if !last && let Some(hint) = &mut state.here_doc {
            let compact = hint.in_substitution() && hint.may_close_group(line);
            if !hint.may_finish(line) {
                continue;
            }
            if compact {
                if hint.exact_ahead(&source.as_bytes()[end..]).unwrap() {
                    continue;
                }
                immediate = true;
            }
        }
        state.here_doc = None;
        let mut text = edited.as_deref().unwrap_or(&source[start..end]);
        if !replay && new_command && blank_or_comment(text, session) {
            if !check
                && tail
                && (!session.interactive || session.command_history_expansion)
                && session.begin_history_line(text)
            {
                session.finish_history_line();
            }
            base_line = line_number + 1;
            start = end;
            edited = None;
            continue;
        }
        let probe = new_command && !last && !session.verbose && !expand_history;
        let parse = |session: &mut Session, unit: &str, eof| {
            let _compact = crate::ScopedCell::enter(&parser::CONFIRMED_COMPACT, immediate);
            // Share the bounded eval cache for repeated source units. Avoid
            // filling it with short setup lines from larger scripts.
            if eval_line.is_some()
                || (session.source_depth != 0
                    && (unit.len() >= 128 || start == 0 && last && line_number == first_line)
                    && !session.reads_aliases())
            {
                eval::parse(session, unit, eof, base_line)
            } else {
                parser::session_source_at(unit, eof, session, base_line).map(eval::Program::Fresh)
            }
        };
        let mut result =
            if let Some(aliases) = backquote.as_deref_mut().filter(|_| session.reads_aliases()) {
                let parsed = aliases.read(text, &source[start..], base_line, || {
                    parse(session, text, last)
                });
                if aliases.next.is_some() {
                    return Flow::Continue(state.status);
                }
                parsed
            } else {
                parse_prefix(session, text, probe, |s| parse(s, text, last))
            };
        // Large incomplete compounds can otherwise reparse each growing prefix.
        // With -n there are no command effects between them. Keep short complete
        // lines on their streaming path, and fall back for precise diagnostics.
        if check_tail
            && !new_command
            && !expand_history
            && !last
            && text.len() >= 2048
            && matches!(result, Err(parser::Error::Incomplete(_)))
        {
            check_tail = false;
            if parser::validate_tail(&source[start..], session, base_line, true) {
                return Flow::Continue(0);
            }
        }
        if probe
            && !(backquote.is_some() && session.reads_aliases())
            && matches!(result, Err(parser::Error::Incomplete(_)))
        {
            let limit = source
                .len()
                .min(end.saturating_add(WINDOW).saturating_add(scan_budget));
            // A sourced file has no per-input history or command-number
            // update. Preserve those boundaries for command strings and eval.
            let batch = if !replay
                && !tail
                && eval_line.is_none()
                && (check || session.source_depth > 0)
            {
                lookahead::function_run(text, &source.as_bytes()[end..], session, |size| {
                    parser::session_source_at(&source[start..end + size], false, session, base_line)
                })
                .map(|(p, n, lines)| (eval::Program::Fresh(p), n, lines))
            } else {
                None
            };
            match batch.map(Ok).unwrap_or_else(|| {
                buffered_compound(
                    text,
                    &source.as_bytes()[end..limit],
                    limit == source.len(),
                    session.reads_aliases(),
                    |size| {
                        let unit = &source[start..end + size];
                        if session.reads_aliases() {
                            parser::compound_source(unit, session, base_line)
                                .map(eval::Program::Fresh)
                        } else {
                            parse(session, unit, false)
                        }
                    },
                )
            }) {
                Ok((program, consumed, extra_lines)) => {
                    end += consumed;
                    line_number += extra_lines;
                    lines = source[end..].split_inclusive('\n');
                    text = &source[start..end];
                    last = end == source.len();
                    result = Ok(program);
                }
                Err(inspected) => {
                    scan_budget = scan_budget.saturating_sub(inspected.saturating_sub(WINDOW))
                }
            }
        }
        let parsed = state.parsed(result, !last, session, check, base_line);
        if matches!(parsed, Parsed::ReadMore) {
            continue;
        }
        // Admit consumed edits, including comments and syntax errors,
        // without exposing unread commands to a running history builtin.
        let remember = if replay {
            !excluded
                && (!session.interactive || session.history_enabled)
                && session.begin_replay_line(text)
        } else {
            matches!(parsed, Parsed::Execute(_))
                && tail
                && (!session.interactive || session.command_history_expansion)
                && session.begin_history_line(text)
        };
        // A replacement that starts in this unit must be flushed before
        // the next edit. An enclosing block still owns its own records.
        let persist = replay && remember && session.interactive && !session.history_deferred();
        let cwd = if persist { session.get("PWD") } else { None };
        let failed = matches!(parsed, Parsed::Failed(_));
        let flow = match parsed {
            Parsed::ReadMore => unreachable!(),
            Parsed::Skip => None,
            Parsed::Failed(flow) => Some(flow),
            Parsed::Execute(program) => {
                if tail && session.command_string {
                    session.command_string_at_end = last;
                }
                let flow = program.run(session, state.status, tail && last);
                session.command_number += usize::from(tail && !session.interactive);
                Some(flow.finish_input_unit())
            }
        };
        // The last edited command still occupies the caller's replaceable
        // slot. A subsequent fc or history -s can replace it on this line.
        if persist && last && !session.history_deferred() {
            session.keep_replay_context(cwd, flow.map_or(state.status, Flow::child_status));
        } else if remember {
            if persist {
                session.persist_current_history(
                    cwd.as_deref(),
                    flow.map_or(state.status, Flow::child_status),
                    None,
                );
            }
            session.finish_history_line();
        }
        match flow {
            Some(Flow::Continue(code)) if !failed => state.record(code),
            Some(other) => return other,
            None => {}
        }
        base_line = line_number + 1;
        start = end;
        edited = None;
    }
    state.finish()
}

pub(crate) fn print_script(session: &Session, input: crate::cli::Input) -> u8 {
    use std::io::Write;
    let source = match input {
        crate::cli::Input::Command(text) => Ok(text),
        crate::cli::Input::File(path) => std::fs::read_to_string(path),
        crate::cli::Input::Stdin => std::io::read_to_string(std::io::stdin().lock()),
    };
    let source = match source {
        Ok(source) => source,
        Err(e) => {
            diagnostic!("{e}");
            return 1;
        }
    };
    match parser::pretty::format(&source, session) {
        Ok(text) => {
            let mut out = std::io::stdout().lock();
            let written = out
                .write_all(text.as_bytes())
                .and_then(|()| {
                    if text.is_empty() || text.ends_with('\n') {
                        Ok(())
                    } else {
                        out.write_all(b"\n")
                    }
                })
                .and_then(|()| out.flush());
            u8::from(written.is_err())
        }
        Err(e) => {
            diagnostic!("{}", e.message());
            2
        }
    }
}
