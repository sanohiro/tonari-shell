use super::array::{Elements, Records};
use super::read::{Input, LineSizes};
use super::{Session, is_identifier};
use crate::Flow;
use std::io::{self, BufRead, Read};
use std::os::fd::RawFd;

pub(crate) struct Options<'a> {
    name: &'a str,
    fd: i32,
    origin: Option<u32>,
    skip: u32,
    limit: u32,
    delimiter: super::read::Delimiter<'a>,
    trim: bool,
    callback: Option<&'a str>,
    quantum: u32,
}

impl<'a> Options<'a> {
    // The trap preflight runs before redirections have been installed.
    // When executing, validate each -u in order, including overridden ones.
    fn parse(args: &'a [String], check_fds: bool) -> Result<Self, (u8, String)> {
        let check = |fd| {
            if check_fds
                && (crate::execute::fd::is_private(fd)
                    || unsafe { libc::fcntl(fd, libc::F_GETFD) } < 0)
            {
                return Err((1, format!("{fd}: invalid file descriptor")));
            }
            Ok(())
        };
        let mut result = Self {
            name: "MAPFILE",
            fd: -1,
            origin: None,
            skip: 0,
            limit: 0,
            delimiter: super::read::Delimiter::NEWLINE,
            trim: false,
            callback: None,
            quantum: 5000,
        };
        let mut args = args;
        while let Some(arg) = crate::builtins::flags::next(&mut args) {
            let mut flags = arg[1..].chars();
            while let Some(flag) = flags.next() {
                if flag == 't' {
                    result.trim = true;
                    continue;
                }
                if !"dOnsucC".contains(flag) {
                    return Err((2, format!("-{flag}: invalid option")));
                }
                let value = crate::builtins::flags::value(flags.as_str(), &mut args)
                    .ok_or_else(|| (2, format!("-{flag}: option requires an argument")))?;
                let count = || crate::builtins::integer_in_range::<u32>(value);
                match flag {
                    'd' => result.delimiter = super::read::Delimiter::first(value),
                    'O' => {
                        result.origin = Some(
                            count().ok_or_else(|| (1, format!("{value}: invalid array origin")))?,
                        )
                    }
                    'n' => {
                        result.limit =
                            count().ok_or_else(|| (1, format!("{value}: invalid line count")))?
                    }
                    's' => {
                        result.skip =
                            count().ok_or_else(|| (1, format!("{value}: invalid line count")))?
                    }
                    'u' => {
                        result.fd = crate::builtins::integer_in_range::<i32>(value)
                            .filter(|&fd| fd >= 0)
                            .ok_or_else(|| {
                                (1, format!("{value}: invalid file descriptor specification"))
                            })?;
                        check(result.fd)?;
                    }
                    'C' => result.callback = Some(value),
                    'c' => {
                        result.quantum = count()
                            .filter(|&n| n > 0)
                            .ok_or_else(|| (1, format!("{value}: invalid callback quantum")))?
                    }
                    _ => unreachable!(),
                }
                break;
            }
        }
        if let Some(name) = args.first() {
            result.name = name;
        }
        let name = result.name;
        if !is_identifier(name) {
            return Err((1, format!("{name}: not a valid identifier")));
        }
        if result.fd < 0 {
            result.fd = 0;
            check(0)?;
        }
        Ok(result)
    }
}

// Full-array reads can keep their block buffer when only an interrupt or
// termination can stop the builtin. Both are handled after storing the prefix.
struct BulkInput<'a> {
    fd: RawFd,
    session: &'a mut Session,
    watch: bool,
}

impl Read for BulkInput<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        loop {
            let result = (|| {
                if self.watch || self.session.has_pending_children() {
                    self.session.wait_for_input(self.fd, None, self.watch)?;
                }
                let len = unsafe { libc::read(self.fd, out.as_mut_ptr().cast(), out.len()) };
                if len < 0 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(len as usize)
                }
            })();
            if let Err(e) = &result
                && e.kind() == io::ErrorKind::Interrupted
                && !(self.watch
                    && (self.session.traps.read_pending()
                        || crate::INTERRUPTED.load(std::sync::atomic::Ordering::Relaxed)))
            {
                continue;
            }
            return result;
        }
    }
}

// A full replacement has no callback or later reader that can observe a
// partially filled array. Build dense indices in order with one bulk load.
fn read_all(
    options: &Options<'_>,
    here: Option<&[u8]>,
    session: &mut Session,
    watch: bool,
    store: &mut dyn FnMut(&str),
) -> io::Result<()> {
    if let Some(mut bytes) = here {
        return records(&mut bytes, options, store);
    }
    // Bulk reads cannot call back into the shell. The enclosing command owns
    // the descriptor until this reader returns, including on interruption.
    let mut reader = io::BufReader::with_capacity(
        64 * 1024,
        BulkInput {
            fd: options.fd,
            session,
            watch,
        },
    );
    let result = records(&mut reader, options, store);
    if result.is_err() && !reader.buffer().is_empty() {
        // Preserve the next record for another reader on the same seekable fd.
        let unread = reader.buffer().len() as libc::off_t;
        unsafe {
            libc::lseek(options.fd, -unread, libc::SEEK_CUR);
        }
    }
    result
}

fn records(
    reader: &mut dyn BufRead,
    options: &Options<'_>,
    store: &mut dyn FnMut(&str),
) -> io::Result<()> {
    let mut pending = Vec::new();
    // Only a private byte slice may stop early. A shared pipe must
    // leave its suffix available to the next consumer.
    let mut remaining = u64::from(options.skip) + u64::from(options.limit);
    let mut skip = options.skip;
    let delimiter = options.delimiter.bytes();
    let delim = delimiter[0];
    let mut append = |bytes: &[u8], has_nul: bool, store: &mut dyn FnMut(&str)| -> io::Result<()> {
        if skip > 0 {
            skip -= 1;
            return Ok(());
        }
        let bytes = if has_nul {
            &bytes[..memchr::memchr(0, bytes).unwrap_or(bytes.len())]
        } else {
            bytes
        };
        store(std::str::from_utf8(bytes).map_err(|_| io::Error::other("expected UTF-8 input"))?);
        Ok(())
    };
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            if !pending.is_empty() {
                append(&pending, true, store)?;
            }
            break;
        }
        let n = buf.len();
        let has_nul = delim != 0 && memchr::memchr(0, buf).is_some();
        // For short, mostly ASCII records, validate the complete lines
        // together. A split scalar or invalid input needs per-record checks
        // so we still commit every valid line before the first error.
        let block = if !has_nul
            && options.limit == 0
            && options.skip == 0
            && delim.is_ascii()
            && n >= 256
            && buf[..128].is_ascii()
            && memchr::memchr(delim, &buf[..128]).is_some()
            && let Some(last) = memchr::memrchr(delim, &buf[n - 128..])
        {
            std::str::from_utf8(&buf[..=n - 128 + last]).ok()
        } else {
            None
        };
        let mut start = 0;
        let last = *delimiter.last().unwrap();
        for i in memchr::memchr_iter(last, buf) {
            let begin = start;
            let record = &buf[begin..=i];
            if delimiter.len() > 1 && !record.ends_with(delimiter) {
                // A UTF-8 delimiter can begin in the previous buffer and end
                // here. Check only its missing prefix across that boundary.
                let missing = delimiter.len().saturating_sub(record.len());
                if missing == 0
                    || !pending.ends_with(&delimiter[..missing])
                    || record != &delimiter[missing..]
                {
                    continue;
                }
            }
            start = i + 1;
            let remove = if options.trim || delim == 0 {
                delimiter.len()
            } else {
                0
            };
            let result = if pending.is_empty() {
                if let Some(text) = block {
                    store(&text[begin..start - remove]);
                    Ok(())
                } else {
                    append(&record[..record.len() - remove], has_nul, store)
                }
            } else {
                pending.extend_from_slice(record);
                let result = append(&pending[..pending.len() - remove], true, store);
                pending.clear();
                result
            };
            if let Err(e) = result {
                reader.consume(start);
                return Err(e);
            }
            if options.limit != 0 {
                remaining -= 1;
                if remaining == 0 {
                    return Ok(());
                }
            }
        }
        pending.extend_from_slice(&buf[start..]);
        reader.consume(n);
    }
    Ok(())
}

pub(crate) fn can_install_trap(session: &Session, args: &[String]) -> bool {
    session.traps.observes_commands()
        || Options::parse(args, false)
            .is_ok_and(|opts| opts.callback.is_some() || !session.memory_array_target(opts.name))
}

#[inline(never)]
pub(super) fn prepare_memory<'a>(
    session: &Session,
    args: &'a [String],
    bytes: &'a [u8],
) -> Option<super::MemoryInput<'a>> {
    let opts = Options::parse(args, true).ok()?;
    (opts.fd == 0 && opts.callback.is_none() && session.memory_array_target(opts.name))
        .then_some(super::MemoryInput::Mapfile(opts, bytes))
}

pub(crate) fn run(
    session: &mut Session,
    command: &str,
    args: &[String],
    last: u8,
    here: Option<(i32, &[u8])>,
    sizes: Option<&mut LineSizes>,
) -> Flow {
    let options = match Options::parse(args, true) {
        Ok(options) => options,
        Err((code, message)) => {
            diagnostic!("{command}: {message}");
            return Flow::Continue(code);
        }
    };
    run_parsed(session, command, options, last, here, sizes)
}

pub(super) fn run_parsed(
    session: &mut Session,
    command: &str,
    options: Options<'_>,
    mut last: u8,
    here: Option<(i32, &[u8])>,
    sizes: Option<&mut LineSizes>,
) -> Flow {
    let fd = options.fd;
    let receiver = |session: &mut Session| {
        session
            .indexed_receiver(options.name, false)
            .inspect_err(|e| {
                diagnostic!("{command}: {}: {e}", options.name);
            })
    };
    let Ok(mut target) = receiver(session) else {
        return Flow::Continue(1);
    };
    let here = here
        .filter(|&(source, _)| source == fd && target == options.name)
        .map(|(_, bytes)| bytes);
    let name = target.as_ref();
    let origin = i64::from(options.origin.unwrap_or(0));
    let live_dirs = session.live_dirstack(name);
    if live_dirs {
        session.dynamic.observe_dirstack();
    }
    let integer = session.integer(name);
    let letter_case = session.variables.get(name).and_then(|v| v.letter_case);
    let watch = session.interactive || session.traps.active();
    if (options.limit == 0 || here.is_some())
        && options.callback.is_none()
        && !integer
        && !session.traps.read_handler()
    {
        // Bulk input has no callbacks. Its case mapping stays fixed while the
        // reader reaps children and fills the array.
        let casing = letter_case.map(|mode| (mode, session.character_locale()));
        let result = if live_dirs {
            // Only existing saved directories accept an assignment. Consume and
            // validate every record, including index zero and the unused suffix.
            let last_slot = session.dir_stack.len() as i64;
            let mut index = origin;
            let mut paths = Vec::new();
            let result = read_all(&options, here, session, watch, &mut |line| {
                if (1..=last_slot).contains(&index) {
                    paths.push(line.to_owned());
                }
                index += 1;
            });
            for (index, path) in (origin.max(1)..).zip(paths) {
                session.assign_element(name, index, path);
            }
            result
        } else if options.origin.is_some() {
            let mut var = session
                .variables
                .remove(name)
                .or_else(|| session.declared_variable(name, false))
                .unwrap_or_default();
            var.mark_declared();
            var.array_assigned = true;
            let promoted = var.elements.is_none();
            let elements = var.make_array();
            let mut index = origin;
            let result = read_all(&options, here, session, watch, &mut |line| {
                if let Some((mode, locale)) = casing {
                    elements.insert(index, mode.convert(line.to_owned(), || locale));
                } else {
                    elements.insert_record(index, line);
                }
                index += 1;
            });
            session.variables.insert(name.into(), var);
            if origin == 0 && index != origin {
                session.input_array_effects(name);
            } else if promoted || index != origin {
                session.refresh_binding_setting(name);
            }
            result
        } else {
            let mut lines = Records::default();
            let result = read_all(&options, here, session, watch, &mut |line| {
                lines.push(line, casing);
            });
            session.replace_input_elements(name, Elements::Records(lines));
            result
        };
        if watch && session.traps.read_pending() {
            return crate::traps::dispatch(session, last);
        }
        if watch && crate::interrupted() {
            return Flow::Unwind(crate::traps::signal_status(libc::SIGINT));
        }
        return match result {
            Ok(()) => Flow::Continue(0),
            Err(e) => {
                diagnostic!("{command}: {}", crate::builtins::os_message(&e));
                Flow::Continue(1)
            }
        };
    }
    let mut input = Input::new(fd);
    let mut watch = watch;
    if !live_dirs {
        if options.origin.is_none() {
            session.replace_array(name, Vec::new());
        } else {
            if !session.variables.contains_key(name)
                && let Some(inherited) = session.declared_variable(name, false)
            {
                session.variables.insert(name.into(), inherited);
            }
            let var = session.variables.entry(name.into()).or_default();
            var.mark_declared();
            var.array_assigned = true;
            if var.elements.is_none() {
                var.make_array();
                session.refresh_binding_setting(name);
            }
        }
    }
    let mut sizes =
        sizes.filter(|_| options.limit == 1 && options.skip == 0 && options.callback.is_none());
    let mut skip = options.skip;
    let mut count = 0u64;
    let mut callback_command = String::new();
    let mut bytes = Vec::new();
    while options.limit == 0 || count < u64::from(options.limit) {
        bytes.clear();
        let mut any = false;
        let mut truncated = false;
        let mut delimiter_prefix = 0;
        loop {
            if watch || !input.seekable && session.has_pending_children() {
                match input.wait(
                    session,
                    last,
                    command,
                    None,
                    watch,
                    &mut crate::traps::dispatch,
                ) {
                    Ok(true) => {}
                    Ok(false) => {
                        // A trap can retarget a nameref or make the array
                        // read-only, just like an explicit callback.
                        let Ok(updated) = receiver(session) else {
                            return Flow::Continue(1);
                        };
                        target = updated;
                        watch = session.interactive || session.traps.active();
                        continue;
                    }
                    Err(flow) => return flow,
                }
            }
            // Wait above checks for traps at each block or record. Seekable
            // input can return its unused suffix before a trap or callback.
            // A shared pipe must still advance one byte at a time.
            if input.seekable && options.delimiter.bytes().len() == 1 {
                match input.record_chunk(1, usize::MAX, options.delimiter, sizes.take()) {
                    Ok(([], _)) => break,
                    Ok((chunk, end)) => {
                        any = true;
                        let delim = options.delimiter.bytes()[0];
                        let consumed = end.map_or(chunk.len(), |i| i + 1);
                        let retained =
                            consumed - usize::from(end.is_some() && (options.trim || delim == 0));
                        if !truncated {
                            let nul = memchr::memchr(0, &chunk[..retained]);
                            bytes.extend_from_slice(&chunk[..nul.unwrap_or(retained)]);
                            truncated = nul.is_some();
                        }
                        if end.is_some() {
                            let unused = chunk.len() - consumed;
                            input.unconsume(unused);
                            break;
                        }
                        continue;
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => {
                        diagnostic!("{command}: {}", crate::builtins::os_message(&e));
                        return Flow::Continue(1);
                    }
                }
            }
            match input.next() {
                Ok(Some(b)) => {
                    any = true;
                    if options.delimiter.advance(b, &mut delimiter_prefix) {
                        if !truncated {
                            if options.trim {
                                bytes.truncate(bytes.len() - (options.delimiter.bytes().len() - 1));
                            } else if b != 0 {
                                bytes.push(b);
                            }
                        }
                        break;
                    }
                    if b == 0 {
                        truncated = true;
                    } else if !truncated {
                        bytes.push(b);
                    }
                }
                Ok(None) => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    diagnostic!("{command}: {}", crate::builtins::os_message(&e));
                    return Flow::Continue(1);
                }
            }
        }
        if !any {
            break;
        }
        if skip > 0 {
            skip -= 1;
            continue;
        }
        let Ok(line) = std::str::from_utf8(&bytes) else {
            diagnostic!("{command}: expected UTF-8 input");
            return Flow::Continue(1);
        };
        let index = origin + count as i64;
        count += 1;
        if let Some(callback) = options.callback
            && count.is_multiple_of(u64::from(options.quantum))
        {
            // A callback can read the same descriptor or replace it.
            drop(input);
            callback_command.clear();
            callback_command.push_str(callback);
            callback_command.push(' ');
            callback_command.push_str(itoa::Buffer::new().format(index));
            callback_command.push(' ');
            crate::word::quote::push_single_quote(&mut callback_command, line);
            match crate::eval_text(session, &callback_command, last) {
                Flow::Continue(code) => last = code,
                flow => return flow,
            }
            let Ok(updated) = receiver(session) else {
                return Flow::Continue(1);
            };
            target = updated;
            input = Input::new(fd);
            watch = session.interactive || session.traps.active();
        }
        if let Err(error) = session.assign_input_element(&target, index, line) {
            diagnostic!("{command}: {error}");
            return Flow::Discard(1);
        }
    }
    Flow::Continue(0)
}
