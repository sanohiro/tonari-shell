use super::*;

pub(super) enum Action<'a> {
    Open(RawFd, &'a str, i32),
    HereInput(RawFd, &'a [u8]),
    Dup(RawFd, RawFd, Option<&'a str>),
    Close(RawFd),
    CloseMoved(RawFd),
}

pub(super) fn action(r: &Redirect) -> Action<'_> {
    match r.target {
        Target::CloseMoved => Action::CloseMoved(r.fd),
        Target::Duplicate if r.word == "-" => Action::Close(r.fd),
        Target::Duplicate => Action::Dup(r.word.parse().unwrap(), r.fd, r.spelling.as_deref()),
        Target::HereDoc { .. } | Target::HereString => Action::HereInput(r.fd, r.word.as_bytes()),
        _ => {
            let flags = match r.target {
                Target::Read => libc::O_RDONLY,
                Target::ReadWrite => libc::O_RDWR | libc::O_CREAT,
                Target::NoClobber => libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
                Target::Clobber | Target::Write => libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC,
                Target::Append => libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND,
                Target::CloseMoved
                | Target::Duplicate
                | Target::MoveWord
                | Target::OutputWord
                | Target::HereDoc { .. }
                | Target::HereString => unreachable!(),
            };
            Action::Open(r.fd, &r.word, flags)
        }
    }
}

pub(super) fn actions(cmd: &PreparedCommand) -> Vec<Action<'_>> {
    cmd.redirects.iter().map(action).collect()
}

pub(super) fn duplicate(src: RawFd, dest: RawFd) -> io::Result<()> {
    loop {
        if unsafe { libc::dup2(src, dest) } >= 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

fn connect_address(
    family: i32,
    kind: i32,
    protocol: i32,
    addr: *const libc::sockaddr,
    size: libc::socklen_t,
) -> io::Result<OwnedFd> {
    let fd = unsafe { libc::socket(family, kind, protocol) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let socket = unsafe { OwnedFd::from_raw_fd(fd) };
    if unsafe { libc::connect(fd, addr, size) } == 0 {
        return Ok(socket);
    }
    let error = io::Error::last_os_error();
    if error.kind() != io::ErrorKind::Interrupted {
        return Err(error);
    }
    // A blocking connect keeps running after EINTR. A second connect is not
    // a retry: wait for the first and query its recorded result.
    let mut event = libc::pollfd {
        fd,
        events: libc::POLLOUT,
        revents: 0,
    };
    while unsafe { libc::poll(&mut event, 1, -1) } < 0 {
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted
            || crate::traps::input_interrupted()
            || crate::INTERRUPTED.load(std::sync::atomic::Ordering::Relaxed)
        {
            return Err(error);
        }
    }
    let mut result: libc::c_int = 0;
    let mut len = std::mem::size_of_val(&result) as libc::socklen_t;
    if unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_ERROR,
            (&mut result as *mut libc::c_int).cast(),
            &mut len,
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    if result != 0 {
        return Err(io::Error::from_raw_os_error(result));
    }
    Ok(socket)
}

// Resolve services as well as numeric ports, and try every address returned for
// the requested protocol. The open descriptor has the same inheritance as open(2).
fn network_redirect(path: &CStr, address: &[u8], kind: i32) -> Option<OwnedFd> {
    let Some(separator) = address.iter().position(|&b| b == b'/') else {
        write_error(path.to_bytes(), b": expected host/port");
        return None;
    };
    let host = &address[..separator];
    let service_start = path.to_bytes().len() - address.len() + separator + 1;
    let service = CStr::from_bytes_with_nul(&path.to_bytes_with_nul()[service_start..]).ok()?;
    if host.is_empty() || service.to_bytes().is_empty() {
        write_error(path.to_bytes(), b": expected host/port");
        return None;
    }
    // Numeric IPv4 datagrams need no resolver or service database. Other address
    // forms, including scoped IPv6, use the system resolver below.
    if kind == libc::SOCK_DGRAM
        && let Some((ip, port)) = std::str::from_utf8(host)
            .ok()
            .and_then(|s| s.parse::<std::net::Ipv4Addr>().ok())
            .zip(
                service
                    .to_str()
                    .ok()
                    .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
                    .and_then(|s| s.parse::<u16>().ok()),
            )
    {
        let mut dest: libc::sockaddr_in = unsafe { std::mem::zeroed() };
        dest.sin_family = libc::AF_INET as _;
        dest.sin_port = port.to_be();
        dest.sin_addr.s_addr = u32::from_ne_bytes(ip.octets());
        let size = std::mem::size_of_val(&dest) as libc::socklen_t;
        #[cfg(target_os = "macos")]
        {
            dest.sin_len = size as u8;
        }
        return match connect_address(
            libc::AF_INET,
            kind,
            0,
            std::ptr::from_ref(&dest).cast(),
            size,
        ) {
            Ok(fd) => Some(fd),
            Err(error) => {
                write_error_detail(
                    path.to_bytes(),
                    b": ",
                    crate::builtins::os_message(&error).as_bytes(),
                );
                None
            }
        };
    }
    let host = CString::new(host).ok()?;
    let mut hints: libc::addrinfo = unsafe { std::mem::zeroed() };
    hints.ai_socktype = kind;
    let mut list = std::ptr::null_mut();
    let result = unsafe { libc::getaddrinfo(host.as_ptr(), service.as_ptr(), &hints, &mut list) };
    if result != 0 {
        write_error_detail(
            path.to_bytes(),
            b": ",
            unsafe { CStr::from_ptr(libc::gai_strerror(result)) }.to_bytes(),
        );
        return None;
    }
    let mut current = list;
    let mut connected = None;
    let mut error = io::Error::from(io::ErrorKind::AddrNotAvailable);
    while let Some(entry) = unsafe { current.as_ref() } {
        match connect_address(
            entry.ai_family,
            kind,
            entry.ai_protocol,
            entry.ai_addr,
            entry.ai_addrlen,
        ) {
            Ok(fd) => {
                connected = Some(fd);
                break;
            }
            Err(e) => error = e,
        }
        current = entry.ai_next;
    }
    unsafe { libc::freeaddrinfo(list) };
    if connected.is_none() {
        write_error_detail(
            path.to_bytes(),
            b": ",
            crate::builtins::os_message(&error).as_bytes(),
        );
    }
    connected
}

pub(super) fn null_device_available() -> bool {
    use std::sync::atomic::{AtomicBool, Ordering};
    static AVAILABLE: AtomicBool = AtomicBool::new(false);
    if AVAILABLE.load(Ordering::Relaxed) {
        return true;
    }
    if open_null_device(libc::O_RDWR).is_some() {
        AVAILABLE.store(true, Ordering::Relaxed);
        return true;
    }
    false
}

pub(super) fn writable_null_flags(flags: i32) -> bool {
    matches!(flags & libc::O_ACCMODE, libc::O_WRONLY | libc::O_RDWR)
}

// Prove both a destination backup and an opened /dev/null could coexist under
// RLIMIT_NOFILE without keeping any cached descriptor open afterwards.
pub(super) fn reserve_null_descriptors(dest: RawFd) -> bool {
    let first = unsafe { libc::fcntl(dest, libc::F_DUPFD_CLOEXEC, fd::FIRST_NONSTANDARD) };
    if first < 0 {
        return false;
    }
    let second = unsafe { libc::fcntl(first, libc::F_DUPFD_CLOEXEC, fd::FIRST_NONSTANDARD) };
    unsafe { libc::close(first) };
    if second < 0 {
        return false;
    }
    unsafe { libc::close(second) };
    true
}

pub(super) fn has_null_redirect(redirects: &[Redirect]) -> bool {
    let Some((r, rest)) = redirects.split_first() else {
        return false;
    };
    if !rest.iter().all(|r| super::spawn::dup_source(r).is_some())
        || !(0..=2).contains(&r.fd)
        || r.word != "/dev/null"
    {
        return false;
    }
    matches!(
        r.target,
        Target::Read | Target::Write | Target::Clobber | Target::Append
    ) && null_device_available()
        && reserve_null_descriptors(r.fd)
}

// Only this standard device can be opened speculatively. Open without create
// or truncate, and inspect the descriptor before committing to the fast path.
// An installation with a missing or regular /dev/null uses normal redirection.
pub(super) fn open_null_redirect(redirects: &[Redirect]) -> Option<(RawFd, OwnedFd)> {
    let (r, rest) = redirects.split_first()?;
    if !rest.iter().all(|r| super::spawn::dup_source(r).is_some()) {
        return None;
    }
    if !(0..=2).contains(&r.fd) || r.word != "/dev/null" {
        return None;
    }
    let flags = match r.target {
        Target::Read => libc::O_RDONLY,
        Target::Write | Target::Clobber => libc::O_WRONLY,
        Target::Append => libc::O_WRONLY | libc::O_APPEND,
        _ => return None,
    };
    Some((
        r.fd,
        super::private_fd(open_null_device(flags)?.into()).ok()?,
    ))
}

pub(crate) fn open_null_device(flags: i32) -> Option<std::fs::File> {
    use std::os::unix::fs::FileTypeExt;
    let raw = unsafe {
        libc::open(
            c"/dev/null".as_ptr(),
            flags | libc::O_NONBLOCK | libc::O_CLOEXEC | libc::O_NOCTTY,
        )
    };
    if raw < 0 {
        return None;
    }
    // SAFETY: open returned a new descriptor and this File takes sole ownership.
    let file = unsafe { std::fs::File::from_raw_fd(raw) };
    if !file.metadata().ok()?.file_type().is_char_device()
        || unsafe { libc::fcntl(raw, libc::F_SETFL, flags) } < 0
    {
        return None;
    }
    Some(file)
}

#[cfg(target_os = "linux")]
fn anonymous_pipe(path: &str) -> bool {
    if path_fd(path).is_none() {
        return false;
    }
    let Ok(path) = CString::new(path) else {
        return false;
    };
    let mut fs = std::mem::MaybeUninit::uninit();
    // PIPEFS_MAGIC from linux/magic.h. Opening a pipefs inode never waits for a peer.
    unsafe {
        libc::statfs(path.as_ptr(), fs.as_mut_ptr()) == 0 && fs.assume_init().f_type == 0x5049_5045
    }
}

pub(super) fn open_redirect(
    path: &str,
    flags: i32,
    session: &mut Session,
    status: u8,
) -> Result<Option<OwnedFd>, Flow> {
    loop {
        let mut interrupted = false;
        use std::os::unix::fs::FileTypeExt;
        let mut fifo = false;
        if session.has_pending_children()
            && let Ok(meta) = std::fs::metadata(path)
            && meta.file_type().is_fifo()
        {
            fifo = true;
            #[cfg(target_os = "macos")]
            if let Some(result) =
                open_fifo_while_reaping(path, flags, &meta, session, &mut interrupted)
                && !interrupted
            {
                return Ok(result);
            }
        }
        let opened = if interrupted {
            None
        } else if fifo {
            #[cfg(target_os = "linux")]
            let may_block = !anonymous_pipe(path);
            #[cfg(not(target_os = "linux"))]
            let may_block = true;
            let wake = may_block.then(|| crate::traps::StreamChildWake::new(&mut session.traps));
            let blocking = wake
                .as_ref()
                .and_then(|wake| wake.generation().map(|generation| (wake, generation)));
            session.jobs.poll_changes(&mut session.traps);
            session.substitutions.reap(&mut session.traps);
            if let Some((wake, generation)) = blocking
                && session.has_pending_children()
            {
                wake.blocking_open(generation, || {
                    open_redirect_once(path, flags, true, &mut interrupted)
                })
            } else {
                open_redirect_once(path, flags, false, &mut interrupted)
            }
        } else {
            open_redirect_once(path, flags, false, &mut interrupted)
        };
        if !interrupted {
            return Ok(opened);
        }
        #[cfg(target_os = "macos")]
        if fifo && session.interactive && crate::interrupted() {
            return Err(Flow::Unwind(crate::traps::signal_status(libc::SIGINT)));
        }
        if fifo {
            session.jobs.poll_changes(&mut session.traps);
            session.substitutions.reap(&mut session.traps);
        }
        if session.traps.in_action() {
            if fifo && !crate::traps::non_child_input_interrupted() {
                continue;
            }
            return Ok(opened);
        }
        match crate::traps::dispatch(session, status) {
            Flow::Continue(_) => {}
            flow => return Err(flow),
        }
    }
}

#[cfg(target_os = "macos")]
fn open_fifo_while_reaping(
    path: &str,
    flags: i32,
    meta: &std::fs::Metadata,
    session: &mut Session,
    interrupted: &mut bool,
) -> Option<Option<OwnedFd>> {
    // devfs duplicates descriptors. Changing blocking mode on that duplicate
    // would also change the caller's original descriptor.
    use std::os::unix::fs::MetadataExt;
    static DEVFS: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    if flags & libc::O_ACCMODE != libc::O_RDONLY && flags & libc::O_EXCL == 0 {
        let devfs = DEVFS.get_or_init(|| std::fs::metadata("/dev/fd").ok().map(|m| m.dev()));
        if Some(meta.dev()) == *devfs {
            return None;
        }
        // A nonblocking writer sees a real peer or fails without leaving an
        // endpoint behind. A speculative read could wake a waiting writer.
        let name = CString::new(path).ok()?;
        let fd = unsafe { libc::open(name.as_ptr(), flags | libc::O_NONBLOCK, 0o666) };
        if fd >= 0 {
            let fd = unsafe { OwnedFd::from_raw_fd(fd) };
            if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags) } == 0 {
                return Some(Some(fd));
            }
            let err = io::Error::last_os_error();
            write_error_detail(
                path.as_bytes(),
                b": ",
                crate::builtins::os_message(&err).as_bytes(),
            );
            return Some(None);
        }
    }
    // An explicit CHLD action must run while the shell waits. Other child
    // exits are bookkeeping and must not roll back a published FIFO endpoint.
    if session.traps.catches(libc::SIGCHLD) {
        return None;
    }
    let watch =
        session.interactive || session.traps.read_handler() || session.traps.watches_termination();
    let done = crate::thread_completion::Completion::default();
    let opener = std::sync::atomic::AtomicUsize::new(0);
    let relaxed = std::sync::atomic::Ordering::Relaxed;
    let mut child = unsafe { std::mem::zeroed() };
    unsafe {
        crate::sys::sigemptyset(&mut child);
        crate::sys::sigaddset(&mut child, libc::SIGCHLD);
    }
    std::thread::scope(|scope| {
        let finished = done.on_drop();
        let worker_id = &opener;
        let worker = std::thread::Builder::new()
            .spawn_scoped(scope, move || {
                let _finished = finished;
                // Only the thread entering open needs this mask. Earlier
                // delivery cannot retract an endpoint it has yet to publish.
                if unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, &child, std::ptr::null_mut()) }
                    != 0
                {
                    return None;
                }
                if watch {
                    worker_id.store(unsafe { libc::pthread_self() } as usize, relaxed);
                }
                Some(open_redirect_once(path, flags, true, interrupted))
            })
            .ok()?;
        while (watch || session.has_pending_children())
            && !done.wait(1, std::time::Duration::from_millis(10))
        {
            session.jobs.poll_changes(&mut session.traps);
            session.substitutions.reap(&mut session.traps);
            // A process signal may have gone to the interpreter just before
            // open. Relay only the signal already pending, and join before
            // executing the callback that can change shell descriptors.
            if watch
                && let Some(sig) = session.traps.fifo_interrupt()
                && let id = opener.load(relaxed)
                && id != 0
            {
                unsafe { libc::pthread_kill(id as libc::pthread_t, sig) };
            }
        }
        worker.join().expect("FIFO opener panicked")
    })
}

fn open_redirect_once(
    path: &str,
    flags: i32,
    child_wake: bool,
    interrupted: &mut bool,
) -> Option<OwnedFd> {
    let bytes = path.as_bytes();
    let mut short = [0u8; 256];
    let owned;
    let path = if bytes.len() < short.len() {
        short[..bytes.len()].copy_from_slice(bytes);
        CStr::from_bytes_with_nul(&short[..=bytes.len()]).ok()
    } else {
        owned = CString::new(bytes).ok();
        owned.as_deref()
    };
    let Some(path) = path else {
        diagnostic!("redirection: path contains NUL");
        return None;
    };
    if let Some(device) = path.to_bytes().strip_prefix(b"/dev/")
        && let Some((kind, address)) = device
            .strip_prefix(b"tcp/")
            .map(|a| (libc::SOCK_STREAM, a))
            .or_else(|| device.strip_prefix(b"udp/").map(|a| (libc::SOCK_DGRAM, a)))
    {
        return network_redirect(path, address, kind);
    }
    let open = |flags| loop {
        let fd = unsafe { libc::open(path.as_ptr(), flags, 0o666 as libc::c_int) };
        if fd >= 0
            || child_wake
            || errno() != libc::EINTR
            || crate::INTERRUPTED.load(std::sync::atomic::Ordering::Relaxed)
            || crate::traps::input_interrupted()
        {
            break fd;
        }
    };
    let mut fd = open(flags);
    if fd < 0 && flags & libc::O_EXCL != 0 && errno() == libc::EEXIST {
        // Open without truncation and inspect the opened object. A path swap
        // cannot turn a permitted device write into truncation of a regular file.
        fd = open(libc::O_WRONLY);
        if fd >= 0 {
            let file = unsafe { std::fs::File::from_raw_fd(fd) };
            if file.metadata().is_ok_and(|m| !m.is_file()) {
                return Some(file.into());
            }
            write_error(path.to_bytes(), b": cannot overwrite existing file");
            return None;
        } else if matches!(errno(), libc::ENOENT | libc::EACCES) {
            write_error(path.to_bytes(), b": cannot overwrite existing file");
            return None;
        }
    }
    if fd < 0 {
        if errno() == libc::EINTR && (child_wake || crate::traps::input_interrupted()) {
            *interrupted = true;
            return None;
        }
        let error = errno();
        let mut buffer = [0 as libc::c_char; 128];
        let reason = if unsafe { libc::strerror_r(error, buffer.as_mut_ptr(), buffer.len()) } == 0 {
            unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_bytes()
        } else {
            b"cannot open redirection"
        };
        write_error_detail(path.to_bytes(), b": ", reason);
        return None;
    }
    Some(unsafe { OwnedFd::from_raw_fd(fd) })
}

impl Action<'_> {
    #[cold]
    pub(super) fn report_save_error(&self, error: io::Error) {
        let subject = match self {
            Self::Open(_, path, _) => path,
            Self::HereInput(..) => "here-document",
            _ => "redirection",
        };
        diagnostic!(
            "{subject}: cannot duplicate fd: {}",
            crate::builtins::os_message(&error)
        );
    }

    pub(super) fn closes_fd(&self) -> bool {
        matches!(self, Self::Close(_) | Self::CloseMoved(_))
    }

    pub(super) fn same_fd(&self) -> bool {
        matches!(self, Self::Dup(from, to, _) if from == to)
    }

    pub(super) fn destination(&self) -> RawFd {
        match *self {
            Self::Open(fd, ..)
            | Self::HereInput(fd, _)
            | Self::Dup(_, fd, _)
            | Self::Close(fd)
            | Self::CloseMoved(fd) => fd,
        }
    }

    fn source_fd(&self) -> Option<RawFd> {
        match self {
            Self::Dup(src, _, _) => Some(*src),
            Self::Open(_, path, _) => path_fd(path),
            _ => None,
        }
    }

    fn references(&self, fd: RawFd) -> bool {
        !self.same_fd() && (self.destination() == fd || self.source_fd() == Some(fd))
    }

    fn references_extra(&self) -> bool {
        !self.same_fd() && (self.destination() >= 3 || self.source_fd().is_some_and(|n| n >= 3))
    }
}

pub(crate) fn path_fd(path: &str) -> Option<RawFd> {
    let bytes = path.as_bytes();
    let number = bytes
        .strip_prefix(b"/dev/fd/")
        .or_else(|| bytes.strip_prefix(b"/proc/self/fd/"))?;
    std::str::from_utf8(number).ok()?.parse().ok()
}

pub(super) fn protect_fds(actions: &[Action<'_>]) -> io::Result<()> {
    if actions.iter().any(Action::references_extra) {
        fd::protect(|fd| actions.iter().any(|a| a.references(fd)))?;
    }
    Ok(())
}

pub(super) fn apply(actions: &[Action<'_>], pipe_limit: usize, session: &mut Session) -> bool {
    if let Err(e) = protect_fds(actions) {
        diagnostic!("redirection: {e}");
        return false;
    }
    apply_protected(actions, pipe_limit, session, 0, None).is_ok()
}

#[derive(Clone, Copy)]
pub(super) enum ApplyFailure {
    At(usize),
    Trap(Flow),
}

// A backup must avoid all sources and destinations, including closed
// numbers. For long lists merge consecutive numbers once, so a single
// failed probe skips a whole reserved range even beyond a free gap.
fn reserved_ranges(actions: &[Action<'_>]) -> Vec<(RawFd, RawFd)> {
    let mut ranges = Vec::new();
    for action in actions.iter().filter(|a| !a.same_fd()) {
        let dst = action.destination();
        ranges.push((dst, dst));
        if let Some(src) = action.source_fd() {
            ranges.push((src, src));
        }
    }
    ranges.sort_unstable();
    ranges.dedup_by(|next, last| {
        if next.0 > last.1.saturating_add(1) {
            return false;
        }
        last.1 = next.1;
        true
    });
    ranges
}

pub(super) struct Undo<'a> {
    // Ordinary builtins keep the three most common slots on the stack.
    // Deferred redirects keep all entries in their ordered restore list.
    pub(super) exec: bool,
    pub(super) standard: &'a mut [SavedFd],
    pub(super) stdin_replaced: &'a mut bool,
    pub(super) extra: &'a mut Vec<(RawFd, SavedFd)>,
}

impl Undo<'_> {
    fn save(
        &mut self,
        session: &mut Session,
        action: &Action<'_>,
        actions: &[Action<'_>],
        ranges: &[(RawFd, RawFd)],
        opened_on_target: bool,
    ) -> io::Result<()> {
        let fd = action.destination();
        let slot = self.standard.get_mut(fd as usize);
        if slot.as_ref().map_or_else(
            || self.extra.iter().any(|(n, _)| *n == fd),
            |s| !matches!(s, SavedFd::Unchanged),
        ) {
            return Ok(());
        }
        let mut original = if opened_on_target {
            SavedFd::Closed
        } else {
            SavedFd::capture_redirect(session, action, actions, ranges)?
        };
        // A live descriptor can survive a lower soft limit, but dup2
        // cannot put it back after a temporary close. Exec closes
        // permanently and only needs restoration on failure.
        if action.closes_fd()
            && !self.exec
            && let SavedFd::Open(file) = &original
            && file.as_raw_fd() < fd
        {
            let mut limit = std::mem::MaybeUninit::uninit();
            if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, limit.as_mut_ptr()) } != 0 {
                return Err(io::Error::last_os_error());
            }
            if fd as libc::rlim_t >= unsafe { limit.assume_init() }.rlim_cur {
                return Err(io::Error::from_raw_os_error(libc::EMFILE));
            }
        }
        if fd == 0 {
            // A trap may have replaced stdin while the source was opening.
            *self.stdin_replaced = session.stdin_replaced;
        }
        original.suspend_pipe(session, fd);
        match slot {
            Some(slot) => *slot = original,
            None => self.extra.push((fd, original)),
        }
        Ok(())
    }
}

pub(super) fn apply_protected(
    actions: &[Action<'_>],
    pipe_limit: usize,
    session: &mut Session,
    status: u8,
    mut undo: Option<Undo<'_>>,
) -> Result<(), ApplyFailure> {
    let ranges = if undo.is_some() && actions.len() >= 16 {
        reserved_ranges(actions)
    } else {
        Vec::new()
    };
    for (index, a) in actions.iter().enumerate() {
        // Open each source before saving its destination. This preserves file
        // creation on a failed save and frees a here input's writer for reuse.
        let fail_save = |error| {
            a.report_save_error(error);
            ApplyFailure::At(index)
        };
        let mut save = |session: &mut Session, opened_on_target| {
            if let Some(undo) = &mut undo {
                undo.save(session, a, actions, &ranges, opened_on_target)?;
            }
            Ok(())
        };
        let mut save_open = |session: &mut Session, mut opened: OwnedFd| {
            let source = opened.as_raw_fd();
            if let Err(error) = save(session, source == a.destination()) {
                // A free slot reserved for a later redirect can hold the
                // source until dup2. Free its original slot for the backup.
                if source >= fd::FIRST_NONSTANDARD
                    && !actions.iter().any(|action| action.references(source))
                    && let Ok(copy) = fd::duplicate_except(source, fd::FIRST_NONSTANDARD, |_| false)
                {
                    opened = copy.into();
                    if save(session, false).is_ok() {
                        return Ok(opened);
                    }
                }
                // The open itself may have occupied a closed stderr.
                drop(opened);
                return Err(fail_save(error));
            }
            Ok(opened)
        };
        match a {
            Action::HereInput(dest, body) => {
                let fail = |error: io::Error| {
                    diagnostic!("here-document: {}", crate::builtins::os_message(&error));
                    ApplyFailure::At(index)
                };
                let fd = here_input::open(body, pipe_limit, session).map_err(fail)?;
                let fd = save_open(session, fd)?;
                if fd.as_raw_fd() != *dest {
                    let result = duplicate(fd.as_raw_fd(), *dest);
                    drop(fd);
                    result.map_err(fail)?;
                } else {
                    if unsafe { libc::fcntl(*dest, libc::F_SETFD, 0) } < 0 {
                        return Err(fail(io::Error::last_os_error()));
                    }
                    let _ = fd.into_raw_fd();
                }
            }
            Action::Open(dest, path, flags) => {
                let Some(fd) =
                    open_redirect(path, *flags, session, status).map_err(ApplyFailure::Trap)?
                else {
                    return Err(ApplyFailure::At(index));
                };
                let fd = save_open(session, fd)?;
                if fd.as_raw_fd() == *dest {
                    let _ = fd.into_raw_fd();
                } else if let Err(error) = duplicate(fd.as_raw_fd(), *dest) {
                    drop(fd);
                    diagnostic!("{dest}: {}", crate::builtins::os_message(&error));
                    return Err(ApplyFailure::At(index));
                }
            }
            Action::Dup(src, dst, label) => {
                if src == dst {
                    continue;
                }
                save(session, false).map_err(fail_save)?;
                if let Err(error) = duplicate(*src, *dst) {
                    if error.raw_os_error() == Some(libc::EBADF) {
                        match label {
                            Some(_) if *dst > 1 => diagnostic!("{dst}: Bad file descriptor"),
                            Some(text) => diagnostic!("{text}: Bad file descriptor"),
                            None => diagnostic!("{src}: Bad file descriptor"),
                        }
                    } else {
                        write_error(b"redirection", b": cannot duplicate file descriptor");
                    }
                    return Err(ApplyFailure::At(index));
                }
            }
            Action::Close(fd) | Action::CloseMoved(fd) => {
                save(session, false).map_err(fail_save)?;
                unsafe { libc::close(*fd) };
            }
        }
    }
    Ok(())
}

fn capture_file(directory: &Path) -> io::Result<std::fs::File> {
    #[cfg(target_os = "linux")]
    if let Ok(path) = CString::new(directory.as_os_str().as_bytes()) {
        let raw = unsafe {
            libc::open(
                path.as_ptr(),
                libc::O_TMPFILE | libc::O_RDWR | libc::O_CLOEXEC,
                0o600 as libc::c_uint,
            )
        };
        if raw >= 0 {
            return Ok(unsafe { std::fs::File::from_raw_fd(raw) });
        }
    }
    crate::temp::anonymous(&directory.join("tonari-capture-XXXXXX"))
}

fn capture_storage(session: &Session) -> io::Result<fd::PrivateFile> {
    use std::os::unix::fs::PermissionsExt;

    // An exec inside the body can retain a copy of stdout. Each capture
    // needs its own seekable file, even after the substitution returns.
    let directory = session.scalar_setting("TMPDIR").filter(|s| !s.is_empty());
    #[cfg(target_os = "linux")]
    if directory.is_none()
        && let Some(file) = crate::temp::memory_file(c"tonari-capture", 0o600)
    {
        return fd::PrivateFile::capture(file);
    }
    let fallback = Path::new("/tmp");
    let file = match directory.as_deref() {
        Some(dir) if dir != "/tmp" => {
            capture_file(Path::new(dir)).or_else(|_| capture_file(fallback))?
        }
        _ => capture_file(fallback)?,
    };
    // The body can reopen its own stdout even under a restrictive umask.
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    fd::PrivateFile::capture(file)
}

// The temporary output and the saved stdout are both private descriptors. A
// redirect inside the body can reuse their numbers without breaking restoration.
pub(crate) fn capture_stdout(
    session: &mut Session,
    run: impl FnOnce(&mut Session) -> Flow,
) -> io::Result<(Flow, Vec<u8>)> {
    use std::io::{Read, Seek, Write};
    io::stdout().flush()?;
    let saved = SavedFd::capture(&Action::Dup(1, 1, None), &[])?;
    let mut file = capture_storage(session)?;
    duplicate(file.as_raw_fd(), 1)?;
    let flow = run(session);
    let flushed = io::stdout().flush();
    if let Err(error) = saved.restore(1) {
        unsafe {
            libc::close(1);
        }
        return Err(error);
    }
    flushed?;
    file.rewind()?;
    let mut output = Vec::new();
    file.read_to_end(&mut output)?;
    Ok((flow, output))
}

pub(crate) fn fd_replaced(session: &mut Session, fd: RawFd, closed: bool) {
    session.stdin_replaced |= fd == 0;
    if session.owed_trace_release == Some(fd) {
        session.owed_trace_release = None;
    }
    session.substitutions.replaced(fd);
    coprocess::replaced(session, fd);
    if closed {
        session.trace_fd_closed(fd);
    }
}

pub(super) enum SavedFd {
    Unchanged,
    Closed,
    Open(fd::PrivateFile),
    Pipe(std::rc::Weak<fd::Endpoint>),
}

// A descriptor opened before a lower soft limit can still be live on
// entry. An exec close must take effect before the next operand expands.
// Only on failed restoration, allow dup2 to put that number back. No
// command runs under the temporary limit and the hard limit never changes.
fn restore_duplicate(src: RawFd, dest: RawFd) -> io::Result<()> {
    let Err(error) = duplicate(src, dest) else {
        return Ok(());
    };
    if error.raw_os_error() != Some(libc::EBADF) {
        return Err(error);
    }
    let mut limit = std::mem::MaybeUninit::uninit();
    if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, limit.as_mut_ptr()) } != 0 {
        return Err(error);
    }
    let limit = unsafe { limit.assume_init() };
    let needed = dest as libc::rlim_t + 1;
    if needed <= limit.rlim_cur || needed > limit.rlim_max {
        return Err(error);
    }
    let raised = libc::rlimit {
        rlim_cur: needed,
        ..limit
    };
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raised) } != 0 {
        return Err(error);
    }
    let result = duplicate(src, dest);
    if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    result
}

impl SavedFd {
    // Record each suspended endpoint for restoration even if a later
    // redirect fails. A nested exec may reuse its original number.
    pub(super) fn suspend_pipe(&mut self, session: &Session, fd: RawFd) {
        if fd < fd::FIRST_NONSTANDARD || !matches!(self, Self::Open(_)) {
            return;
        }
        let owner = fd::pipe_ends(session).find(|end| end.owns(fd));
        if let Some(end) = owner {
            let Self::Open(file) = std::mem::replace(self, Self::Unchanged) else {
                unreachable!()
            };
            end.suspend(fd, file);
            *self = Self::Pipe(Rc::downgrade(end));
        }
    }

    pub(super) fn commit(&self, fd: RawFd) {
        // Let fd_replaced retire the original endpoint on a permanent exec.
        if let Self::Pipe(saved) = self
            && let Some(end) = saved.upgrade()
        {
            end.resume(fd);
        }
    }

    pub(super) fn restore_all(
        session: &mut Session,
        stdin_replaced: bool,
        saved: impl IntoIterator<Item = (RawFd, Self)>,
    ) -> io::Result<()> {
        let mut result = Ok(());
        for (fd, original) in saved {
            // A nested command may have reused the temporarily vacant
            // number. Its new owner must not later close the restored fd.
            if fd >= fd::FIRST_NONSTANDARD {
                session.substitutions.replaced(fd);
                coprocess::replaced(session, fd);
            }
            let restores_input = fd == 0 && !matches!(original, Self::Unchanged);
            if let Err(e) = original.restore(fd) {
                result = Err(e);
            } else if restores_input {
                // The inner exec no longer owns stdin. In particular,
                // lastpipe still needs to restore the outer reader.
                session.stdin_replaced = stdin_replaced;
            }
        }
        result
    }

    fn capture_redirect(
        session: &mut Session,
        action: &Action<'_>,
        actions: &[Action<'_>],
        ranges: &[(RawFd, RawFd)],
    ) -> io::Result<Self> {
        Self::capture_from(action, actions, ranges).inspect_err(|_| {
            // Bash closes n>&- even if it cannot reserve an undo descriptor.
            // Retire its owner before another pipe can reuse the number.
            if let Action::Close(fd) = action {
                unsafe { libc::close(*fd) };
                fd_replaced(session, *fd, true);
            }
        })
    }

    pub(super) fn capture(action: &Action<'_>, actions: &[Action<'_>]) -> io::Result<Self> {
        Self::capture_from(action, actions, &[])
    }

    fn capture_from(
        action: &Action<'_>,
        actions: &[Action<'_>],
        ranges: &[(RawFd, RawFd)],
    ) -> io::Result<Self> {
        let fd = action.destination();
        let reserved_end = |n| {
            if ranges.is_empty() {
                return actions.iter().any(|a| a.references(n)).then_some(n);
            }
            let i = ranges.partition_point(|&(_, end)| end < n);
            ranges
                .get(i)
                .and_then(|&(start, end)| (start <= n).then_some(end))
        };
        match fd::duplicate_skipping(fd, fd::SHELL_FD_MIN, reserved_end)
            .or_else(|_| fd::duplicate_skipping(fd, fd::FIRST_NONSTANDARD, reserved_end))
        {
            Ok(file) => Ok(Self::Open(fd::PrivateFile::backup(file))),
            Err(e) if e.raw_os_error() == Some(libc::EBADF) => Ok(Self::Closed),
            Err(e) => Err(e),
        }
    }

    pub(super) fn restore(self, fd: RawFd) -> io::Result<()> {
        // Relocation drops the old File. Closing that number again could
        // close an unrelated file opened in the meantime.
        let vacated = fd >= fd::FIRST_NONSTANDARD
            && !matches!(self, Self::Unchanged)
            && fd::protect(|current| current == fd)?;
        match self {
            Self::Unchanged => {}
            Self::Closed => {
                if !vacated {
                    unsafe { libc::close(fd) };
                }
            }
            Self::Open(file) => restore_duplicate(file.as_raw_fd(), fd)?,
            Self::Pipe(saved) => {
                if let Some(end) = saved.upgrade()
                    && let Some((file, flags)) = end.resume(fd)
                {
                    if let Err(error) = restore_duplicate(file.as_raw_fd(), fd) {
                        end.detach();
                        return Err(error);
                    }
                    // dup2 clears close-on-exec. Coprocess ends are private
                    // to shell commands, process substitutions are inherited.
                    if flags > 0 && unsafe { libc::fcntl(fd, libc::F_SETFD, flags) } < 0 {
                        let error = io::Error::last_os_error();
                        end.close();
                        return Err(error);
                    }
                } else if !vacated {
                    unsafe { libc::close(fd) };
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_ranges_include_sources_and_keep_unreserved_gaps() {
        let actions = [
            Action::Close(12),
            Action::Dup(10, 10, None),
            Action::Open(15, "/dev/fd/11", libc::O_RDONLY),
            Action::Dup(13, 12, None),
            Action::CloseMoved(16),
            Action::HereInput(9, b""),
            Action::Close(i32::MAX),
            Action::Close(i32::MAX),
        ];
        assert_eq!(
            reserved_ranges(&actions),
            [(9, 9), (11, 13), (15, 16), (i32::MAX, i32::MAX)]
        );
    }

    #[test]
    fn only_effective_actions_relocate_private_files() {
        let file = fd::PrivateFile::new(std::fs::File::open("/dev/null").unwrap()).unwrap();
        let n = file.as_raw_fd();
        protect_fds(&[Action::Dup(n, n, None)]).unwrap();
        assert_eq!(file.as_raw_fd(), n);
        protect_fds(&[Action::Dup(n, n, None), Action::Dup(n, 1, None)]).unwrap();
        assert_ne!(file.as_raw_fd(), n);
    }

    #[test]
    fn restore_relocates_a_tracked_file_before_reusing_its_number() {
        for saved in [SavedFd::Closed, SavedFd::Pipe(std::rc::Weak::new())] {
            let tracked = fd::PrivateFile::new(std::fs::File::open("/dev/null").unwrap()).unwrap();
            let original = tracked.as_raw_fd();
            saved.restore(original).unwrap();
            assert_ne!(tracked.as_raw_fd(), original);
            // Another test can already own the original number here.
            assert!(unsafe { libc::fcntl(tracked.as_raw_fd(), libc::F_GETFD) } >= 0);
        }
    }
}
