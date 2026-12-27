use std::io;
use std::time::{Duration, Instant};

use super::Session;
use crate::Flow;
use crate::parser::is_identifier;

// A shell delimiter is one UTF-8 character. Empty -d selects the NUL byte.
#[derive(Clone, Copy)]
pub(super) struct Delimiter<'a>(&'a [u8]);

impl<'a> Delimiter<'a> {
    pub(super) const NEWLINE: Self = Self(b"\n");

    pub(super) fn first(value: &'a str) -> Self {
        Self(
            value
                .chars()
                .next()
                .map_or(b"\0", |c| &value.as_bytes()[..c.len_utf8()]),
        )
    }

    pub(super) fn bytes(self) -> &'a [u8] {
        self.0
    }

    fn find(self, bytes: &[u8]) -> Option<usize> {
        if let [b] = self.0 {
            memchr::memchr(*b, bytes)
        } else {
            memchr::memmem::find(bytes, self.0)
        }
    }

    // UTF-8 continuation bytes can never begin another occurrence.
    pub(super) fn advance(self, b: u8, matched: &mut usize) -> bool {
        if b == self.0[*matched] {
            *matched += 1;
        } else {
            *matched = usize::from(b == self.0[0]);
        }
        *matched == self.0.len()
    }
}

pub(crate) struct Options<'a> {
    raw: bool,
    literal_names: bool,
    ordinary_names: bool,
    silent: bool,
    edit: Option<bool>,
    initial: Option<&'a str>,
    delimiter: Delimiter<'a>,
    max_chars: Option<usize>,
    exact: bool,
    redirect_word: bool,
    fd: i32,
    explicit_fd: bool,
    timeout: Option<Duration>,
    prompt: Option<&'a str>,
    names: &'a [String],
    array: Option<&'a str>,
}

fn options<'a>(
    session: &Session,
    args: &'a [String],
    redirect_word: bool,
) -> Result<Options<'a>, (u8, String)> {
    let mut opts = Options {
        raw: false,
        literal_names: false,
        ordinary_names: false,
        silent: false,
        edit: None,
        initial: None,
        delimiter: Delimiter::NEWLINE,
        max_chars: None,
        exact: false,
        redirect_word,
        fd: 0,
        explicit_fd: false,
        timeout: None,
        prompt: None,
        names: &[],
        array: None,
    };
    let mut args = args;
    while let Some(arg) = crate::builtins::flags::next(&mut args) {
        let mut flags = arg[1..].chars();
        while let Some(flag) = flags.next() {
            if flag == 'e' || flag == 'E' {
                opts.edit = Some(flag == 'e');
                continue;
            }
            if flag == 's' {
                opts.silent = true;
                continue;
            }
            if flag == 'r' {
                opts.raw = true;
                continue;
            }
            if !matches!(flag, 'a' | 'd' | 'u' | 'n' | 'N' | 'p' | 't' | 'i') {
                return Err((2, format!("-{flag}: invalid option")));
            }
            let value = crate::builtins::flags::value(flags.as_str(), &mut args)
                .ok_or_else(|| (2, format!("-{flag}: option requires an argument")))?;
            match flag {
                'a' => opts.array = Some(value),
                'd' => opts.delimiter = Delimiter::first(value),
                'n' | 'N' => {
                    opts.max_chars = Some(
                        crate::builtins::integer_operand(value)
                            .and_then(|v| i32::try_from(v).ok())
                            .filter(|v| *v >= 0)
                            .ok_or_else(|| (1, format!("{value}: invalid number")))?
                            as usize,
                    );
                    // A later -n changes the count but does not undo -N.
                    opts.exact |= flag == 'N';
                }
                'u' => {
                    opts.fd = crate::builtins::integer_in_range::<i32>(value)
                        .ok_or_else(|| (1, format!("{value}: invalid file descriptor")))?;
                    if opts.fd < 0 {
                        return Err((1, format!("{value}: invalid file descriptor")));
                    }
                    if crate::execute::fd::is_private(opts.fd)
                        || unsafe { libc::fcntl(opts.fd, libc::F_GETFD) } < 0
                    {
                        return Err((1, bad_descriptor(opts.fd)));
                    }
                    opts.explicit_fd = true;
                }
                'i' => opts.initial = Some(value),
                'p' => opts.prompt = Some(value),
                't' => {
                    opts.timeout =
                        Some(timeout(value).ok_or_else(|| {
                            (1, format!("{value}: invalid timeout specification"))
                        })?);
                }
                _ => unreachable!(),
            }
            break;
        }
    }
    opts.names = args;
    if opts.timeout.is_none() {
        opts.timeout = session
            .scalar_setting("TMOUT")
            .and_then(|value| timeout(&value))
            .filter(|duration| !duration.is_zero());
    }
    Ok(opts)
}

// read accepts an optional sign and decimal seconds, rounded to microseconds.
// Reject integer overflow instead of wrapping a long delay into a short one.
fn timeout(value: &str) -> Option<Duration> {
    let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if !whole
        .bytes()
        .chain(fraction.bytes())
        .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let seconds = if whole.is_empty() {
        0
    } else {
        whole.parse::<i64>().ok()? as u64
    };
    let mut micros = 0;
    for i in 0..6 {
        micros = micros * 10
            + fraction
                .as_bytes()
                .get(i)
                .map_or(0, |&b| u64::from(b - b'0'));
    }
    micros += u64::from(fraction.as_bytes().get(6).is_some_and(|&b| b >= b'5'));
    let duration = Duration::from_secs(seconds) + Duration::from_micros(micros);
    (!value.starts_with('-') || duration.is_zero()).then_some(duration)
}

// For seekable files predict only a byte count, so edits and competing
// readers stay visible. Only a proven private pipeline can retain bytes.
#[derive(Default)]
pub(crate) struct LineSizes {
    pipe: Option<Box<Input>>,
    offset: libc::off_t,
    lengths: [u16; 32],
    pub(crate) literal_names: bool,
    ordinary_names: bool,
    left: usize,
}

impl LineSizes {
    pub(crate) fn for_command(words: &[String]) -> Self {
        // Only these two spellings put plain targets immediately after
        // the flag. Leave descriptor parsing and validation to options().
        let [name, flag, names @ ..] = words else {
            return Self::default();
        };
        if name != "read"
            || !(flag == "-r" || flag.starts_with("-ru") && flag.len() > 3)
            || names.is_empty()
            || !names.iter().all(|s| is_identifier(s))
        {
            return Self::default();
        }
        Self {
            literal_names: true,
            ordinary_names: names
                .iter()
                .all(|n| Session::ordinary_assignment(n) && !Session::builtin_readonly(n)),
            ..Self::default()
        }
    }

    fn take(&mut self, offset: libc::off_t) -> usize {
        if self.left == 0 || offset != self.offset {
            self.left = 0;
            return 4096;
        }
        self.left -= 1;
        let length = self.lengths[self.left];
        self.offset = offset.saturating_add(length.into());
        length as usize
    }

    fn remember(&mut self, offset: libc::off_t, tail: &[u8]) {
        self.offset = offset;
        self.left = 0;
        let mut start = 0;
        for end in memchr::memchr_iter(b'\n', tail).take(self.lengths.len()) {
            self.lengths[self.left] = (end + 1 - start) as u16;
            start = end + 1;
            self.left += 1;
        }
        self.lengths[..self.left].reverse();
    }
}

pub(super) struct Input {
    fd: i32,
    pub(super) seekable: bool,
    offset: libc::off_t,
    data: [std::mem::MaybeUninit<u8>; 4096],
    position: usize,
    end: usize,
    // Bytes the last FIONREAD reported and this reader has not consumed yet.
    queued: usize,
}

impl Input {
    pub(super) fn new(fd: i32) -> Self {
        let offset = unsafe { libc::lseek(fd, 0, libc::SEEK_CUR) };
        Self {
            fd,
            offset,
            seekable: offset >= 0,
            data: [std::mem::MaybeUninit::uninit(); 4096],
            position: 0,
            end: 0,
            queued: 0,
        }
    }

    // False asks the caller to recompute its deadline and any input lookahead.
    // A handler can replace the descriptor or consume input through another name.
    pub(super) fn wait(
        &mut self,
        session: &mut Session,
        last: u8,
        command: &str,
        remaining: Option<Duration>,
        watch: bool,
        dispatch: &mut dyn FnMut(&mut Session, u8) -> Flow,
    ) -> Result<bool, Flow> {
        // A pipe cannot return bytes already fetched for this read. Consume
        // that prefix before giving a trap access to the underlying fd.
        if watch && (self.seekable || self.position == self.end) && session.traps.terminal_pending()
        {
            let fd = self.fd;
            self.rewind();
            let flow = dispatch(session, last);
            if !matches!(flow, Flow::Continue(_)) {
                return Err(flow);
            }
            *self = Self::new(fd);
            return Ok(false);
        }
        if watch
            && crate::INTERRUPTED.load(std::sync::atomic::Ordering::Relaxed)
            && crate::interrupted()
        {
            return Err(Flow::Unwind(crate::traps::signal_status(libc::SIGINT)));
        }
        if remaining == Some(Duration::ZERO) {
            return Err(Flow::Continue(crate::traps::signal_status(libc::SIGALRM)));
        }
        if self.position != self.end || remaining.is_none() && self.seekable {
            return Ok(true);
        }
        if remaining.is_none() && !self.seekable {
            // Data already queued requires no signal-mask change or blocking wait.
            // A pipe is read one byte at a time, so reuse the last count until
            // this reader has consumed it instead of asking the kernel per byte.
            // Another reader sharing the descriptor can still drain it between
            // the check and read(2), as it could before the count was cached.
            if self.queued > 0 {
                return Ok(true);
            }
            let mut queued: libc::c_int = 0;
            if unsafe { libc::ioctl(self.fd, libc::FIONREAD, &mut queued) } == 0 && queued > 0 {
                self.queued = queued as usize;
                return Ok(true);
            }
        }
        match session.wait_for_input(self.fd, remaining, watch) {
            Ok(true) => Ok(true),
            Ok(false) => Err(Flow::Continue(crate::traps::signal_status(libc::SIGALRM))),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => Ok(false),
            Err(error) => {
                diagnostic!("{command}: {error}");
                Err(Flow::Continue(1))
            }
        }
    }

    pub(super) fn next(&mut self) -> io::Result<Option<u8>> {
        Ok(self.chunk(1, 1)?.first().copied())
    }

    pub(super) fn unconsume(&mut self, count: usize) {
        self.position -= count;
    }

    pub(super) fn chunk(&mut self, read_ahead: usize, take: usize) -> io::Result<&[u8]> {
        self.fill(read_ahead, take, self.data.len())
    }

    // Only the first chunk starts at the offset observed when opening the
    // reader. A hint changes the read size, never the delimiter or the data.
    pub(super) fn record_chunk(
        &mut self,
        read_ahead: usize,
        take: usize,
        delimiter: Delimiter<'_>,
        sizes: Option<&mut LineSizes>,
    ) -> io::Result<(&[u8], Option<usize>)> {
        let offset = self.offset;
        let mut predicted = sizes.filter(|_| self.seekable && delimiter.bytes() == b"\n");
        let size = predicted
            .as_mut()
            .map_or(self.data.len(), |s| s.take(offset));
        let bytes = self.fill(read_ahead, take, size)?;
        let end = delimiter.find(bytes);
        if let (Some(sizes), Some(i)) = (predicted, end)
            && i + 1 < bytes.len()
        {
            let consumed = i + 1;
            sizes.remember(offset.saturating_add(consumed as _), &bytes[consumed..]);
        }
        Ok((bytes, end))
    }

    fn fill(&mut self, read_ahead: usize, take: usize, capacity: usize) -> io::Result<&[u8]> {
        if self.position == self.end {
            // Reading beyond a delimiter on a pipe would take input from the
            // following shell command, since the kernel cannot rewind its fd.
            let capacity = if self.seekable {
                capacity.min(self.data.len())
            } else {
                read_ahead.min(self.data.len())
            };
            let n = unsafe { libc::read(self.fd, self.data.as_mut_ptr().cast(), capacity) };
            if n < 0 {
                return Err(io::Error::last_os_error());
            }
            self.position = 0;
            self.end = n as usize;
            self.queued = self.queued.saturating_sub(self.end);
        }
        let start = self.position;
        self.position += take.min(self.end - start);
        // read initialized the prefix ending at self.end.
        Ok(unsafe {
            std::slice::from_raw_parts(self.data.as_ptr().add(start).cast(), self.position - start)
        })
    }
}

impl Input {
    fn rewind(&mut self) {
        if self.seekable && self.end > self.position {
            unsafe {
                libc::lseek(
                    self.fd,
                    -((self.end - self.position) as libc::off_t),
                    libc::SEEK_CUR,
                )
            };
        }
        self.position = self.end;
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        self.rewind();
    }
}

struct TerminalGuard {
    fd: i32,
    original: libc::termios,
    // Dropped after tcsetattr restores the user's tty.
    _signals: crate::traps::TerminalSignals,
}

impl TerminalGuard {
    fn configure(fd: i32, silent: bool, single: bool) -> Option<Self> {
        let mut original = std::mem::MaybeUninit::uninit();
        if unsafe { crate::sys::tcgetattr(fd, original.as_mut_ptr()) } != 0 {
            return None;
        }
        let original = unsafe { original.assume_init() };
        let mut modes = original;
        if silent {
            modes.c_lflag &= !(libc::ECHO | libc::ECHONL);
        }
        if single {
            modes.c_lflag &= !libc::ICANON;
            modes.c_cc[libc::VMIN] = 1;
            modes.c_cc[libc::VTIME] = 0;
        }
        let signals = crate::traps::TerminalSignals::new(fd, original, false).ok()?;
        if unsafe { crate::sys::tcsetattr(fd, libc::TCSANOW, &modes) } < 0 {
            return None;
        }
        Some(Self {
            fd,
            original,
            _signals: signals,
        })
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        unsafe {
            crate::sys::tcsetattr(self.fd, libc::TCSANOW, &self.original);
        }
    }
}

pub(super) fn prepare_memory<'a>(
    session: &Session,
    args: &'a [String],
    bytes: &'a [u8],
    redirect_word: bool,
) -> Option<super::MemoryInput<'a>> {
    let opts = options(session, args, redirect_word).ok()?;
    if opts.fd != 0 || opts.max_chars == Some(0) {
        return None;
    }
    let (line, status) = memory_record(session, &opts, bytes)?;
    Some(super::MemoryInput::Read(opts, line, status))
}

fn memory_record<'a>(
    session: &Session,
    opts: &Options<'_>,
    bytes: &'a [u8],
) -> Option<(&'a str, u8)> {
    if opts.timeout.is_none()
        && opts.edit.is_none()
        && opts
            .array
            .is_none_or(|name| session.memory_array_target(name))
        && opts.names.iter().all(|s| session.plain_read_target(s))
        && (!opts.names.is_empty() || session.plain_read_target("REPLY"))
    {
        // A short ASCII request cannot observe the rest of a long
        // here string. In particular a later escape need not force I/O.
        let bytes = match opts.max_chars {
            Some(n) if n < bytes.len() && bytes[..n].is_ascii() => &bytes[..n],
            _ => bytes,
        };
        let delimiter = (!opts.exact && (opts.raw || opts.delimiter.bytes() != b"\\"))
            .then(|| opts.delimiter.find(bytes))
            .flatten();
        let end = delimiter.unwrap_or(bytes.len());
        let line = &bytes[..end];
        if (opts.raw || !line.contains(&b'\\'))
            && !line.contains(&0)
            && let Ok(text) = std::str::from_utf8(line)
        {
            if let Some(limit) = opts.max_chars {
                let mut chars = text.char_indices();
                if limit == 0 {
                    return Some(("", 0));
                }
                if chars.nth(limit - 1).is_some() {
                    let end = chars.next().map_or(text.len(), |(end, _)| end);
                    return Some((&text[..end], 0));
                }
            }
            return Some((text, u8::from(delimiter.is_none())));
        }
    }
    None
}

fn bad_descriptor(fd: i32) -> String {
    format!(
        "{fd}: invalid file descriptor: {}",
        crate::builtins::os_message(&io::Error::from_raw_os_error(libc::EBADF))
    )
}

pub(super) fn run(
    session: &mut Session,
    args: &[String],
    here: Option<(i32, &[u8])>,
    last: u8,
    redirect_word: bool,
    mut sizes: Option<&mut LineSizes>,
    whole_line: bool,
) -> Flow {
    let mut opts = match options(session, args, redirect_word) {
        Ok(opts) => opts,
        Err((code, e)) => {
            diagnostic!("read: {e}");
            return Flow::Continue(code);
        }
    };
    if opts.timeout.is_some_and(|duration| !duration.is_zero()) {
        // A positive read deadline applies to a terminal or pipe. Regular
        // files complete at filesystem speed even with a very short timeout.
        let mut stat = std::mem::MaybeUninit::uninit();
        if unsafe { libc::fstat(opts.fd, stat.as_mut_ptr()) } == 0
            && unsafe { stat.assume_init() }.st_mode & libc::S_IFMT == libc::S_IFREG
        {
            opts.timeout = None;
        }
    }
    if opts.timeout == Some(Duration::ZERO) {
        // Without -u this is a readiness probe on stdin, including closed stdin.
        let ready = !crate::execute::fd::is_private(opts.fd)
            && crate::traps::wait_readable(opts.fd, Some(Duration::ZERO), None).unwrap_or(false);
        return Flow::Continue(u8::from(!ready));
    }
    // An invalid first name leaves the record available to the next reader.
    // Later names are checked as each field is assigned.
    opts.literal_names = sizes.as_ref().is_some_and(|s| s.literal_names);
    opts.ordinary_names = sizes.as_ref().is_some_and(|s| s.ordinary_names);
    if !opts.literal_names
        && let Some(name) = opts.names.first()
        && !session.valid_output_target(name)
    {
        diagnostic!("read: {name}: invalid identifier");
        return Flow::Continue(1);
    }
    if opts.max_chars == Some(0) {
        // A zero-length read tests the actual access mode without taking
        // input. Even a failed probe assigns the empty record.
        let mut byte = 0u8;
        let failed = crate::execute::fd::is_private(opts.fd)
            || unsafe { libc::read(opts.fd, (&mut byte as *mut u8).cast(), 0) } < 0;
        return assign_fields(session, &opts, "", &[], u8::from(failed));
    }
    if !opts.explicit_fd
        && (crate::execute::fd::is_private(opts.fd)
            || (opts.timeout.is_some() || session.interactive || session.traps.active())
                && unsafe { libc::fcntl(opts.fd, libc::F_GETFD) } < 0)
    {
        diagnostic!("read: {}", bad_descriptor(opts.fd));
        return Flow::Continue(1);
    }
    // The normal redirect installed a fresh descriptor. A plain assignment
    // has no callback or subscript that could observe its file position.
    if let Some((source, bytes)) = here
        && source == opts.fd
        && let Some((line, status)) = memory_record(session, &opts, bytes)
    {
        return assign_fields(session, &opts, line, &[], status);
    }
    let mut edited = None;
    let edit = opts.edit.filter(|_| {
        opts.fd == 0
            && !opts.silent
            && opts.max_chars.is_none()
            && opts.delimiter.bytes() == b"\n"
            && unsafe { crate::sys::isatty(0) } == 1
    });
    let single = opts.max_chars.is_some_and(|n| n > 0) || opts.delimiter.bytes() != b"\n";
    let mut terminal = if edit.is_none() && (opts.silent || single) {
        TerminalGuard::configure(opts.fd, opts.silent, single)
    } else {
        None
    };
    let mut timed_out = false;
    if let Some(files_only) = edit {
        let mut history = crate::history::History::default();
        let deadline = crate::input_deadline(opts.timeout);
        let result = crate::editor::line(
            opts.prompt.unwrap_or(""),
            &mut history,
            session,
            last,
            crate::editor::Start::Read {
                initial: opts.initial.unwrap_or(""),
                files_only,
            },
            false,
            None,
        );
        drop(deadline);
        match result {
            Ok(crate::editor::Input::Line(text)) => edited = Some(text.into_bytes().into_iter()),
            Ok(crate::editor::Input::Directory(_)) => unreachable!(),
            Ok(crate::editor::Input::End) => edited = Some(Vec::new().into_iter()),
            Ok(crate::editor::Input::PasteCanceled(signal)) => {
                return Flow::Unwind(crate::traps::signal_status(signal));
            }
            Ok(crate::editor::Input::Cancel) => {
                return Flow::Unwind(crate::traps::signal_status(libc::SIGINT));
            }
            Ok(crate::editor::Input::Control(flow)) => return flow,
            // Like a plain read -t, leave no earlier value in the variables.
            Err(e) if e.kind() == io::ErrorKind::TimedOut => {
                timed_out = true;
                edited = Some(Vec::new().into_iter());
            }
            Err(e) => {
                diagnostic!("read: {e}");
                return Flow::Continue(1);
            }
        }
    }
    if edit.is_none()
        && let Some(prompt) = opts.prompt
        && unsafe { crate::sys::isatty(opts.fd) } == 1
    {
        stderr_text!("{prompt}");
    }
    // A pending signal may run another read. Take ownership until assignment
    // completes and only retain buffers suitable for ordinary line input.
    thread_local! {static LINE: std::cell::Cell<Vec<u8>> = const {std::cell::Cell::new(Vec::new())};}
    let mut line = LINE.take();
    let mut escaped = Vec::new();
    let mut slash = false;
    let mut delimiter_prefix = 0;
    let mut chars = 0;
    let mut validated = 0;
    let started = opts.timeout.map(|timeout| (Instant::now(), timeout));
    let private =
        session.private_line_input && whole_line && !opts.explicit_fd && opts.timeout.is_none();
    let mut ordinary;
    let input = if private {
        sizes
            .take()
            .unwrap()
            .pipe
            .get_or_insert_with(|| Box::new(Input::new(opts.fd)))
            .as_mut()
    } else {
        ordinary = Input::new(opts.fd);
        &mut ordinary
    };
    // Read through the first unescaped delimiter and leave the rest
    // of the pipe available to subsequent consumers. An indexed destination
    // can run another read while expanding its subscript; only plain names
    // allow us to reuse this caller-supplied byte boundary.
    let mut known_prefix = here
        .filter(|(fd, _)| {
            *fd == opts.fd
                && opts.max_chars.is_none()
                && opts.timeout.is_none()
                && edited.is_none()
                && opts.names.iter().all(|s| is_identifier(s))
        })
        .map_or(0, |(_, data)| {
            let mut start = 0;
            while let Some(n) = opts.delimiter.find(&data[start..]) {
                let end = start + n;
                let next = end + opts.delimiter.bytes().len();
                if opts.raw
                    || data[start..end]
                        .iter()
                        .rev()
                        .take_while(|&&b| b == b'\\')
                        .count()
                        .is_multiple_of(2)
                {
                    return next;
                }
                start = next;
            }
            data.len()
        });
    if private {
        known_prefix = usize::MAX;
    }
    let mut watch = terminal.is_some() || session.interactive || session.traps.active();
    let status = loop {
        if let Some(limit) = opts.max_chars {
            match std::str::from_utf8(&line[validated..]) {
                Ok(_) if chars >= limit => break 0,
                Ok(_) => validated = line.len(),
                Err(e) if e.error_len().is_none() => validated += e.valid_up_to(),
                Err(_) => break 1,
            }
        }
        let remaining = started.map(|(start, timeout)| timeout.saturating_sub(start.elapsed()));
        if edited.is_none()
            && (watch || remaining.is_some() || !input.seekable && session.has_pending_children())
        {
            let mut dispatch = |session: &mut Session, last| {
                // A trap can invoke a nested read, change traps or replace the fd.
                let had_modes = terminal.take().is_some();
                let flow = crate::traps::dispatch(session, last);
                if had_modes && matches!(flow, Flow::Continue(_)) {
                    terminal = TerminalGuard::configure(opts.fd, opts.silent, single);
                }
                flow
            };
            match input.wait(session, last, "read", remaining, watch, &mut dispatch) {
                Ok(true) => {}
                Ok(false) => {
                    known_prefix = 0;
                    watch = terminal.is_some() || session.interactive || session.traps.active();
                    continue;
                }
                Err(Flow::Continue(code)) if code > 128 => break code,
                Err(flow) => return flow,
            }
        }
        let input_byte = if let Some(bytes) = &mut edited {
            Ok(bytes.next())
        } else if !opts.raw
            && !slash
            && !opts.exact
            && opts.max_chars.is_none()
            && opts.delimiter.bytes().len() == 1
            && input.seekable
        {
            match input.chunk(1, usize::MAX) {
                Ok([]) => Ok(None),
                Ok(bytes)
                    if !watch
                        && remaining.is_none()
                        && memchr::memchr3(opts.delimiter.bytes()[0], b'\\', 0, bytes)
                            .is_some_and(|i| bytes[i] == b'\\') =>
                {
                    // Consume escapes within this block without returning to
                    // the wait loop for each byte. Carry a trailing slash.
                    let mut used = 0;
                    let mut found = false;
                    for &b in bytes {
                        used += 1;
                        if slash {
                            slash = false;
                            if b == b'\n' || b == 0 {
                                continue;
                            }
                            escaped.push(line.len());
                        } else if b == b'\\' {
                            slash = true;
                            continue;
                        } else if b == opts.delimiter.bytes()[0] {
                            found = true;
                            break;
                        }
                        if b != 0 {
                            line.push(b);
                        }
                    }
                    input.position -= bytes.len() - used;
                    if found {
                        break 0;
                    }
                    continue;
                }
                Ok(bytes) => {
                    let special = memchr::memchr3(opts.delimiter.bytes()[0], b'\\', 0, bytes);
                    let n = special.unwrap_or(bytes.len());
                    line.extend_from_slice(&bytes[..n]);
                    if let Some(index) = special {
                        let b = bytes[index];
                        let unused = bytes.len() - index - 1;
                        input.position -= unused;
                        Ok(Some(b))
                    } else {
                        continue;
                    }
                }
                Err(e) => Err(e),
            }
        } else if opts.raw
            && opts.delimiter.bytes().len() == 1
            && !opts.exact
            && opts.timeout.is_none()
            && (input.seekable || known_prefix != 0)
        {
            // For -n, at most the remaining character count in bytes is always
            // safe. Seekable input can rewind bytes past an earlier delimiter.
            let take = opts
                .max_chars
                .map_or(usize::MAX, |limit| limit.saturating_sub(chars).max(1));
            let predicted = sizes.take().filter(|_| opts.max_chars.is_none());
            match input.record_chunk(known_prefix.max(1), take, opts.delimiter, predicted) {
                Ok(([], _)) => Ok(None),
                Ok((bytes, end)) => {
                    known_prefix = known_prefix.saturating_sub(bytes.len());
                    let data = &bytes[..end.unwrap_or(bytes.len())];
                    let unused = bytes.len() - data.len();
                    if opts.max_chars.is_some() {
                        chars += if data.is_ascii() {
                            data.len() - memchr::memchr_iter(0, data).count()
                        } else {
                            data.iter().filter(|&&b| b != 0 && b & 0xc0 != 0x80).count()
                        };
                    }
                    if memchr::memchr(0, data).is_none() {
                        line.extend_from_slice(data);
                    } else {
                        line.extend(data.iter().copied().filter(|&b| b != 0));
                    }
                    if end.is_some() {
                        input.position -= unused - 1;
                        break 0;
                    }
                    continue;
                }
                Err(e) => Err(e),
            }
        } else if opts.exact && opts.timeout.is_none() {
            // A character consumes at least one byte. This much buffered input
            // is ours even on a pipe with another command waiting after read.
            let remaining = opts.max_chars.unwrap().saturating_sub(chars).max(1);
            let take = if opts.raw { remaining } else { 1 };
            match input.chunk(remaining, take) {
                Ok([]) => Ok(None),
                Ok(bytes) if opts.raw => {
                    if bytes.is_ascii() && memchr::memchr(0, bytes).is_none() {
                        line.extend_from_slice(bytes);
                        chars += bytes.len();
                    } else {
                        for &b in bytes {
                            if b != 0 {
                                line.push(b);
                                chars += usize::from(b & 0xc0 != 0x80);
                            }
                        }
                    }
                    continue;
                }
                Ok(bytes) => Ok(Some(bytes[0])),
                Err(e) => Err(e),
            }
        } else {
            input.chunk(known_prefix.max(1), 1).map(|s| {
                known_prefix = known_prefix.saturating_sub(s.len());
                s.first().copied()
            })
        };
        let b = match input_byte {
            Ok(Some(b)) => b,
            Ok(None) => break 1,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => {
                if e.raw_os_error() == Some(libc::EBADF) {
                    diagnostic!(
                        "read: {}: invalid file descriptor: {}",
                        opts.fd,
                        crate::builtins::os_message(&e)
                    );
                } else {
                    diagnostic!("read: {}", crate::builtins::os_message(&e));
                }
                return Flow::Continue(1);
            }
        };
        if slash {
            delimiter_prefix = 0;
            slash = false;
            if b == b'\n' || b == 0 {
                continue;
            }
            escaped.push(line.len());
        } else if b == b'\\' && !opts.raw {
            delimiter_prefix = 0;
            slash = true;
            continue;
        } else if !opts.exact && opts.delimiter.advance(b, &mut delimiter_prefix) {
            line.truncate(line.len() - (opts.delimiter.bytes().len() - 1));
            break 0;
        }
        if b == 0 {
            continue;
        }
        chars += usize::from(b & 0xc0 != 0x80);
        line.push(b);
    };
    let status = if timed_out {
        crate::traps::signal_status(libc::SIGALRM)
    } else {
        status
    };
    drop(terminal);
    if !private {
        input.rewind(); // Subscript expansion during assignment can read this fd.
    }
    let Ok(record) = std::str::from_utf8(&line) else {
        diagnostic!("read: expected UTF-8 input");
        return Flow::Continue(1);
    };
    let flow = if whole_line {
        let name = &opts.names[0];
        match session.assign_builtin_target(name, record) {
            Ok(()) => Flow::Continue(status),
            Err(e) => input_assignment_error(session, name, e, 1),
        }
    } else {
        assign_fields(session, &opts, record, &escaped, status)
    };
    if line.capacity() <= 8192 {
        line.clear();
        LINE.set(line);
    }
    flow
}

pub(super) fn assign_fields(
    session: &mut Session,
    opts: &Options<'_>,
    line: &str,
    escaped: &[usize],
    status: u8,
) -> Flow {
    if let Some(name) = opts.array
        && !is_identifier(name)
    {
        diagnostic!("read: {name}: not a valid identifier");
        return Flow::Continue(1);
    }
    if opts.names.is_empty() && opts.array.is_none() {
        if session.readonly("REPLY") {
            diagnostic!("read: REPLY: readonly variable");
            return Flow::Continue(2);
        }
        return match session.assign_builtin_target("REPLY", line) {
            Ok(()) => Flow::Continue(status),
            Err(error) => input_assignment_error(session, "REPLY", error, 2),
        };
    }
    let ifs = if opts.exact {
        std::borrow::Cow::Borrowed("")
    } else if opts.redirect_word {
        session.bound_ifs()
    } else {
        session.ifs()
    };
    let assign = |session: &mut Session, name: &str, value: &str, last: bool| {
        if !opts.literal_names && !session.valid_output_target(name) {
            diagnostic!("read: {name}: invalid identifier");
            return Err(Flow::Continue(1));
        }
        // Only the spelling is fixed. Recheck attributes and exports on every write.
        if opts.ordinary_names
            && let Some(var) = session.variables.value_mut(name, session.allexport)
            && !var.nameref
            && var.assign_existing(std::borrow::Cow::Borrowed(value), false, session.allexport)
        {
            return Ok(());
        }
        session
            .assign_builtin_target(name, value)
            .map_err(|e| input_assignment_error(session, name, e, if last { 1 } else { 2 }))
    };
    let split = !ifs.is_empty();
    if opts.array.is_none()
        && (!split
            || escaped.is_empty()
                && (ifs == crate::word::DEFAULT_IFS
                    || opts.names.len() == 1 && ifs.bytes().all(|b| matches!(b, 9..=13 | b' '))))
    {
        // With whitespace separators the last name takes the trimmed remainder.
        // Stop searching as soon as we have split off the earlier names.
        let mut rest = if ifs.is_empty() {
            line
        } else if ifs == crate::word::DEFAULT_IFS {
            line.trim_matches([' ', '\t', '\n'])
        } else {
            line.trim_matches(|c: char| ifs.contains(c))
        };
        for (i, name) in opts.names.iter().enumerate() {
            let last = i + 1 == opts.names.len();
            let value = if !last
                && split
                && let Some(n) = memchr::memchr3(b' ', b'\t', b'\n', rest.as_bytes())
            {
                let (field, tail) = rest.split_at(n);
                rest = tail.trim_start_matches([' ', '\t', '\n']);
                field
            } else {
                std::mem::take(&mut rest)
            };
            if let Err(flow) = assign(session, name, value, last) {
                return flow;
            }
        }
        return Flow::Continue(status);
    }
    let mut small = [(0, 0); 8];
    let mut large = Vec::new();
    let mut count = 0;
    let use_stack = opts.array.is_none() && opts.names.len() <= small.len();
    // A final non-separator guarantees another field after any
    // separator. Once all names have a span, the last takes the rest.
    let limit = if opts.array.is_none() && !line.ends_with(|c| ifs.contains(c)) {
        opts.names.len()
    } else {
        usize::MAX
    };
    let end = scan_fields(line, escaped, &ifs, |range| {
        if use_stack {
            if let Some(slot) = small.get_mut(count) {
                *slot = range;
            }
        } else if opts.array.is_some() || count < opts.names.len() {
            large.push(range);
        }
        count += 1;
        count < limit
    });
    if let Some(target) = opts.array {
        let target = match session.indexed_receiver(target, false) {
            Ok(target) => target,
            Err(e) => {
                diagnostic!("read: {target}: {e}");
                return Flow::Continue(1);
            }
        };
        if session.integer(&target) {
            session.replace_array(&target, Vec::new());
            for (index, (s, e)) in large.into_iter().enumerate() {
                if let Err(error) = session.assign_input_element(&target, index as i64, &line[s..e])
                {
                    diagnostic!("read: {error}");
                    return Flow::Discard(1);
                }
            }
        } else {
            session.replace_array(
                &target,
                large.into_iter().map(|(s, e)| line[s..e].into()).collect(),
            );
        }
        return Flow::Continue(status);
    }
    let spans = if use_stack {
        &small[..count.min(small.len())]
    } else {
        &large[..]
    };
    let fields = count;
    let count = opts.names.len();
    for (i, name) in opts.names.iter().enumerate() {
        let value = spans.get(i).map_or("", |&(start, finish)| {
            let finish = if i + 1 == count && fields > count {
                end
            } else {
                finish
            };
            &line[start..finish]
        });
        if let Err(flow) = assign(session, name, value, i + 1 == count) {
            return flow;
        }
    }
    Flow::Continue(status)
}

fn input_assignment_error(
    session: &Session,
    name: &str,
    error: &'static str,
    readonly_status: u8,
) -> Flow {
    if error == crate::session::SUBSCRIPT_RANGE {
        diagnostic!("read: {name}: bad array subscript");
        return Flow::Continue(1);
    }
    diagnostic!("read: {name}: {error}");
    session.assignment_failure(name, error, readonly_status)
}

// Store spans into the original line so the last named variable can retain
// separators between the remaining fields (e.g. "a  b  c").
fn scan_fields(
    line: &str,
    escaped: &[usize],
    ifs: &str,
    mut push: impl FnMut((usize, usize)) -> bool,
) -> usize {
    let mut start = 0;
    let mut end = 0;
    let mut after_space = false;
    // Both lists are in byte order. Skip escapes on non-separators, too.
    let mut escaped = escaped.iter().copied().peekable();
    crate::word::separators(line, ifs, |offset, sep| {
        while escaped.next_if(|&pos| pos < offset).is_some() {}
        if escaped.next_if_eq(&offset).is_some() {
            return true;
        }
        let space = crate::word::is_ifs_whitespace(sep);
        if start < offset {
            if !push((start, offset)) {
                return false;
            }
            end = offset;
            after_space = space;
        } else if !space {
            if !after_space && !push((offset, offset)) {
                return false;
            }
            after_space = false;
        }
        start = offset + sep.len();
        if !space {
            end = start;
        }
        true
    });
    if start < line.len() {
        push((start, line.len()));
        end = line.len();
    }
    end
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field_ranges(line: &str, escaped: &[usize], ifs: &str) -> (Vec<(usize, usize)>, usize) {
        let mut fields = Vec::new();
        let end = scan_fields(line, escaped, ifs, |field| {
            fields.push(field);
            true
        });
        (fields, end)
    }

    #[test]
    fn read_retains_the_last_variables_original_separators() {
        let line = "  a   b c  ";
        let (spans, end) = field_ranges(line, &[], crate::word::DEFAULT_IFS);
        assert_eq!(&line[spans[1].0..end], "b c");
        let line = "x:y:z:";
        let (spans, end) = field_ranges(line, &[], ":");
        assert_eq!(&line[spans[1].0..end], "y:z:");
        assert_eq!(field_ranges("a b", &[1], " ").0, [(0, 3)]);
    }
}
