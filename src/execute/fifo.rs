// Darwin can publish a blocked FIFO opener to its peer, then roll it back on
// EINTR. Keep that one open alive while the shell collects children or runs
// traps. A private socket carries the descriptor into the shell on completion.
use super::*;
use std::os::unix::net::UnixStream;

#[repr(C)]
struct Rights {
    header: libc::cmsghdr,
    fd: RawFd,
}

fn message(code: &mut i32, data: &mut libc::iovec, rights: &mut Rights) -> libc::msghdr {
    data.iov_base = std::ptr::from_mut(code).cast();
    data.iov_len = size_of::<i32>();
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = data;
    msg.msg_iovlen = 1;
    msg.msg_control = std::ptr::from_mut(rights).cast();
    msg.msg_controllen = size_of::<Rights>() as _;
    msg
}

fn rights() -> Rights {
    Rights {
        header: libc::cmsghdr {
            cmsg_len: unsafe { libc::CMSG_LEN(size_of::<RawFd>() as _) },
            cmsg_level: libc::SOL_SOCKET,
            cmsg_type: libc::SCM_RIGHTS,
        },
        fd: -1,
    }
}

static CONTROL: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

fn open_file(path: &CStr, flags: i32) -> io::Result<OwnedFd> {
    let fd = unsafe { libc::open(path.as_ptr(), flags, 0o666) };
    if fd >= 0 {
        return Ok(unsafe { OwnedFd::from_raw_fd(fd) });
    }
    if flags & libc::O_EXCL == 0 || errno() != libc::EEXIST {
        return Err(io::Error::last_os_error());
    }
    let fd = unsafe { libc::open(path.as_ptr(), libc::O_WRONLY) };
    if fd >= 0 {
        let fd = unsafe { std::fs::File::from_raw_fd(fd) };
        if fd.metadata().is_ok_and(|meta| !meta.is_file()) {
            return Ok(fd.into());
        }
    } else if !matches!(errno(), libc::ENOENT | libc::EACCES) {
        return Err(io::Error::last_os_error());
    }
    Err(io::Error::from_raw_os_error(libc::EEXIST))
}

// While an ordinary script waits there is no user code to run. The syscall
// can share its resulting FD directly with the main thread, which reaps jobs.
fn open_while_reaping(
    path: &CStr,
    flags: i32,
    session: &mut Session,
) -> Option<io::Result<OwnedFd>> {
    let done = crate::thread_completion::Completion::default();
    let mut all = unsafe { std::mem::zeroed() };
    unsafe { libc::sigfillset(&mut all) };
    std::thread::scope(|scope| {
        let mask = crate::traps::SignalMask::block(&all).ok()?;
        let finished = done.on_drop();
        let worker = std::thread::Builder::new()
            .spawn_scoped(scope, move || {
                let _finished = finished;
                open_file(path, flags)
            })
            .ok()?;
        drop(mask);
        while session.has_pending_children() && !done.wait(1, std::time::Duration::from_millis(10))
        {
            session.jobs.poll_changes(&mut session.traps);
            session.substitutions.reap(&mut session.traps);
        }
        Some(worker.join().expect("FIFO opener panicked"))
    })
}

fn transfer(socket: RawFd, path: &CStr, flags: i32) -> ! {
    // The parent never sends data. A disconnect ends an outstanding open
    // even if the shell was killed before it could reap this private child.
    unsafe {
        if libc::setpgid(0, 0) < 0 {
            libc::_exit(1);
        }
        CONTROL.store(socket, std::sync::atomic::Ordering::Relaxed);
        libc::signal(libc::SIGIO, stop_if_disconnected as *const () as usize);
        if libc::fcntl(socket, libc::F_SETOWN, libc::getpid()) < 0
            || libc::fcntl(socket, libc::F_SETFL, libc::O_ASYNC) < 0
        {
            libc::_exit(1);
        }
        let mut mask = std::mem::zeroed();
        libc::sigfillset(&mut mask);
        libc::sigdelset(&mut mask, libc::SIGIO);
        libc::sigprocmask(libc::SIG_SETMASK, &mask, std::ptr::null_mut());
        stop_if_disconnected(0);
        let result = open_file(path, flags);
        let (mut code, fd) = match result {
            Ok(fd) => (0, fd.into_raw_fd()),
            Err(error) => (error.raw_os_error().unwrap_or(libc::EIO), -1),
        };
        let mut ancillary = rights();
        ancillary.fd = fd;
        let mut data = std::mem::zeroed();
        let mut msg = message(&mut code, &mut data, &mut ancillary);
        if fd < 0 {
            msg.msg_control = std::ptr::null_mut();
            msg.msg_controllen = 0;
        }
        libc::sendmsg(socket, &msg, 0);
        libc::_exit(0);
    }
}

extern "C" fn stop_if_disconnected(_: libc::c_int) {
    unsafe {
        let saved = *libc::__error();
        let mut byte = 0u8;
        if libc::recv(
            CONTROL.load(std::sync::atomic::Ordering::Relaxed),
            std::ptr::from_mut(&mut byte).cast(),
            1,
            libc::MSG_PEEK | libc::MSG_DONTWAIT,
        ) == 0
        {
            libc::_exit(0);
        }
        *libc::__error() = saved;
    }
}

fn receive(socket: RawFd) -> io::Result<OwnedFd> {
    let mut code = 0;
    let mut ancillary = rights();
    let mut data = unsafe { std::mem::zeroed() };
    let mut msg = message(&mut code, &mut data, &mut ancillary);
    let n = unsafe { libc::recvmsg(socket, &mut msg, 0) };
    if n < 0 {
        return Err(io::Error::last_os_error());
    }
    if code != 0 {
        return Err(io::Error::from_raw_os_error(code));
    }
    if msg.msg_flags & libc::MSG_CTRUNC != 0 {
        return Err(io::Error::from_raw_os_error(libc::EMFILE));
    }
    if n == size_of::<i32>() as isize
        && msg.msg_controllen as usize == size_of::<Rights>()
        && ancillary.fd >= 0
    {
        return Ok(unsafe { OwnedFd::from_raw_fd(ancillary.fd) });
    }
    Err(io::Error::other("FIFO opener closed without a descriptor"))
}

// A fileport retains the control socket without occupying a shell fd during
// a trap, and its send right is local to this process across fork and exec.
unsafe extern "C" {
    fn fileport_makeport(fd: RawFd, port: *mut libc::mach_port_t) -> i32;
    fn fileport_makefd(port: libc::mach_port_t) -> RawFd;
    static mach_task_self_: libc::mach_port_t;
    fn mach_port_deallocate(task: libc::mach_port_t, port: libc::mach_port_t) -> i32;
}

struct Channel(libc::mach_port_t);

impl Channel {
    fn new(socket: UnixStream) -> io::Result<Self> {
        let mut port = 0;
        if unsafe { fileport_makeport(socket.as_raw_fd(), &mut port) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(port))
    }

    fn socket(&self) -> io::Result<OwnedFd> {
        let fd = unsafe { fileport_makefd(self.0) };
        if fd < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(unsafe { OwnedFd::from_raw_fd(fd) })
        }
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        unsafe {
            mach_port_deallocate(mach_task_self_, self.0);
        }
    }
}

struct Opener {
    pid: libc::pid_t,
    channel: Option<Channel>,
}
impl Drop for Opener {
    fn drop(&mut self) {
        self.channel.take();
        while unsafe { libc::waitpid(self.pid, std::ptr::null_mut(), 0) } < 0
            && errno() == libc::EINTR
        {}
    }
}

pub(super) fn open(
    path: &str,
    flags: i32,
    session: &mut Session,
    status: u8,
) -> Option<Result<Option<OwnedFd>, Flow>> {
    let c_path = CString::new(path).ok()?;
    // A nonblocking writer either connects to a real reader immediately or
    // sees ENXIO without leaving an endpoint behind. An unconnected reader
    // has no equivalent probe: merely opening it can wake a waiting writer.
    if flags & libc::O_ACCMODE != libc::O_RDONLY && flags & libc::O_EXCL == 0 {
        let fd = unsafe { libc::open(c_path.as_ptr(), flags | libc::O_NONBLOCK, 0o666) };
        if fd >= 0 {
            let fd = unsafe { OwnedFd::from_raw_fd(fd) };
            if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, flags) } == 0 {
                return Some(Ok(Some(fd)));
            }
            let err = io::Error::last_os_error();
            write_error_detail(
                path.as_bytes(),
                b": ",
                crate::builtins::os_message(&err).as_bytes(),
            );
            return Some(Ok(None));
        }
    }
    let setup = || -> io::Result<_> {
        let (reader, peer) = UnixStream::pair()?;
        let channel = Channel::new(reader)?;
        // Close inherited pipe endpoints too. A retained writer would postpone
        // EOF for an unrelated command while this helper waits on its FIFO.
        crate::editor::probe::join_workers();
        let files: Vec<i32> = std::fs::read_dir("/dev/fd")?
            .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
            .collect();
        let mut all = unsafe { std::mem::zeroed() };
        unsafe { libc::sigfillset(&mut all) };
        let _mask = crate::traps::SignalMask::block(&all)?;
        let pid = unsafe { libc::fork() };
        if pid < 0 {
            return Err(io::Error::last_os_error());
        }
        if pid == 0 {
            let socket = peer.as_raw_fd();
            for fd in files {
                if fd != socket {
                    unsafe { libc::close(fd) };
                }
            }
            transfer(socket, &c_path, flags);
        }
        Ok(Opener {
            pid,
            channel: Some(channel),
        })
    };
    let ordinary = !session.interactive
        && !session.traps.read_handler()
        && !session.traps.watches_termination();
    let result = if ordinary {
        open_while_reaping(&c_path, flags, session)?
    } else {
        match setup() {
            Ok(opener) => loop {
                if crate::interrupted() {
                    return Some(Err(Flow::Unwind(crate::traps::signal_status(libc::SIGINT))));
                }
                let in_action = session.traps.in_action();
                if in_action && crate::traps::non_child_input_interrupted() {
                    return Some(Ok(None));
                }
                // A CHLD callback queued during another trap runs after that trap.
                // It must not repeatedly interrupt a wait for the ready descriptor.
                let timeout = in_action.then(|| std::time::Duration::from_millis(50));
                let socket = match opener.channel.as_ref().unwrap().socket() {
                    Ok(fd) => fd,
                    Err(e) => break Err(e),
                };
                match session.wait_for_input(socket.as_raw_fd(), timeout, !in_action) {
                    Ok(true) => match receive(socket.as_raw_fd()) {
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        result => break result,
                    },
                    Ok(false) => continue,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                        drop(socket);
                        if session.traps.in_action() {
                            if crate::traps::non_child_input_interrupted() {
                                return Some(Ok(None));
                            }
                        } else if let flow = crate::traps::dispatch(session, status)
                            && !matches!(flow, Flow::Continue(_))
                        {
                            return Some(Err(flow));
                        }
                    }
                    Err(e) => break Err(e),
                }
            },
            Err(_) => return None,
        }
    };
    match result {
        Ok(fd) => Some(Ok(Some(fd))),
        Err(e) => {
            if flags & libc::O_EXCL != 0 && e.raw_os_error() == Some(libc::EEXIST) {
                write_error(path.as_bytes(), b": cannot overwrite existing file");
            } else {
                write_error_detail(
                    path.as_bytes(),
                    b": ",
                    crate::builtins::os_message(&e).as_bytes(),
                );
            }
            Some(Ok(None))
        }
    }
}
