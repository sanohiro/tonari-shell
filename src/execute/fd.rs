use std::cell::RefCell;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, RawFd};
use std::rc::{Rc, Weak};

pub(crate) const FIRST_NONSTANDARD: RawFd = 3;
pub(crate) const SHELL_FD_MIN: RawFd = 10;
pub(crate) const PROCESS_SUBSTITUTION_MIN: RawFd = 64;
const PRIVATE_FD_MAX: RawFd = 255;
const PRIVATE_FD_STEPS: &[RawFd] = &[
    PRIVATE_FD_MAX,
    128,
    PROCESS_SUBSTITUTION_MIN,
    32,
    16,
    SHELL_FD_MIN + 1,
    SHELL_FD_MIN,
    FIRST_NONSTANDARD,
];

// A temporary redirect can occupy a pipe's public number while the
// original description lives in a private backup. Only the active owner
// may close that number. Retirement also cancels any pending restoration.
enum PipeState {
    Open(RawFd),
    Saved(PrivateFile, i32),
    Closed,
}

pub(super) struct Endpoint(RefCell<PipeState>);

impl Endpoint {
    pub(super) fn new(fd: RawFd) -> Rc<Self> {
        Rc::new(Self(RefCell::new(PipeState::Open(fd))))
    }

    pub(super) fn owns(&self, fd: RawFd) -> bool {
        matches!(*self.0.borrow(), PipeState::Open(n) if n == fd)
    }

    pub(super) fn detach(&self) {
        self.0.replace(PipeState::Closed);
    }

    pub(super) fn suspend(&self, fd: RawFd, file: PrivateFile) {
        // Keep the backup with its owner so a forked shell can release
        // inherited writers even when the original stack never returns.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        self.0.replace(PipeState::Saved(file, flags));
    }

    pub(super) fn resume(&self, fd: RawFd) -> Option<(PrivateFile, i32)> {
        let mut state = self.0.borrow_mut();
        if matches!(*state, PipeState::Saved(..))
            && let PipeState::Saved(file, flags) =
                std::mem::replace(&mut *state, PipeState::Open(fd))
        {
            return Some((file, flags));
        }
        None
    }

    fn discard_backup(&self) {
        if matches!(*self.0.borrow(), PipeState::Saved(..)) {
            self.detach();
        }
    }

    pub(super) fn close(&self) {
        if let PipeState::Open(fd) = self.0.replace(PipeState::Closed) {
            unsafe { libc::close(fd) };
        }
    }
}

pub(super) fn pipe_ends(session: &crate::Session) -> impl Iterator<Item = &Rc<Endpoint>> {
    session
        .substitutions
        .active
        .iter()
        .chain(session.coprocesses.iter().flat_map(|job| &job.fds))
}

// A child may still use live public endpoints. It will never unwind the
// parent's redirect scope, so its private copies must not delay EOF.
pub(crate) fn discard_parent_redirects(session: &crate::Session) {
    for end in pipe_ends(session) {
        end.discard_backup();
    }
    // A user can copy a pipe onto an ordinary descriptor. Its saved
    // writer and any private capture readers belong to the parent stack.
    close_inherited_files(false);
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        self.close();
    }
}

// Rust opens /dev/null on missing standard descriptors before calling main.
// A shell must preserve an inherited close for both builtins and children.
mod standard_at_exec {
    use std::sync::atomic::{AtomicU8, Ordering};

    static CLOSED: AtomicU8 = AtomicU8::new(0);

    #[used]
    #[cfg_attr(target_os = "linux", unsafe(link_section = ".init_array"))]
    #[cfg_attr(target_os = "macos", unsafe(link_section = "__DATA,__mod_init_func"))]
    static SAVE: extern "C" fn() = {
        extern "C" fn save() {
            let mut mask = 0;
            for fd in 0..3 {
                if unsafe { libc::fcntl(fd, libc::F_GETFD) } < 0
                    && std::io::Error::last_os_error().raw_os_error() == Some(libc::EBADF)
                {
                    mask |= 1 << fd;
                }
            }
            CLOSED.store(mask, Ordering::Relaxed);
        }
        save
    };

    pub(crate) fn restore() {
        let mut mask = CLOSED.load(Ordering::Relaxed);
        while mask != 0 {
            unsafe { libc::close(mask.trailing_zeros() as libc::c_int) };
            mask &= mask - 1;
        }
    }
}

pub(crate) use standard_at_exec::restore as restore_standard_at_exec;

// Only an abandoned parent stack can hold an empty slot.
type FileSlot = RefCell<Option<File>>;

struct Registration {
    slot: Weak<FileSlot>,
    parent_only: bool,
}

thread_local! {
    static PRIVATE: RefCell<Vec<Registration>> = const { RefCell::new(Vec::new()) };
}

// Scripts, the controlling tty and temporary redirection backups can all outlive
// a shell command. Every owner observes the new number when a user needs that fd.
#[derive(Clone)]
pub(crate) struct PrivateFile(Rc<FileSlot>);

impl PrivateFile {
    pub(crate) fn with_file<T>(&self, f: impl FnOnce(&File) -> T) -> T {
        f(self.0.borrow().as_ref().unwrap())
    }

    pub(crate) fn read_at(&self, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
        use std::os::unix::fs::FileExt;
        self.0.borrow().as_ref().unwrap().read_at(buffer, offset)
    }

    pub(crate) fn metadata(&self) -> io::Result<std::fs::Metadata> {
        self.0.borrow().as_ref().unwrap().metadata()
    }

    pub(crate) fn duplicate(fd: BorrowedFd<'_>) -> io::Result<Self> {
        let raw = fd.as_raw_fd();
        let copy = duplicate_high(raw, |_| false)?;
        Ok(Self::track(copy, false))
    }

    pub(crate) fn new(file: File) -> io::Result<Self> {
        Self::register_high(file, false)
    }

    // The child inherits stdout and any public aliases. Only the parent
    // rewinds this private copy after the substitution has finished.
    pub(super) fn capture(file: File) -> io::Result<Self> {
        Self::register_high(file, true)
    }

    fn register_high(file: File, parent_only: bool) -> io::Result<Self> {
        let fd = file.as_raw_fd();
        let file = if fd < PRIVATE_FD_MAX {
            match duplicate_high(fd, |_| false) {
                Ok(copy) => copy,
                Err(_) if fd >= FIRST_NONSTANDARD => file,
                Err(error) => return Err(error),
            }
        } else {
            file
        };
        Ok(Self::track(file, parent_only))
    }

    pub(super) fn backup(file: File) -> Self {
        Self::track(file, true)
    }

    fn track(file: File, parent_only: bool) -> Self {
        let file = Rc::new(RefCell::new(Some(file)));
        PRIVATE.with_borrow_mut(|entries| {
            entries.retain(|entry| entry.slot.strong_count() != 0);
            crate::session::trim_vec(entries);
            entries.push(Registration {
                slot: Rc::downgrade(&file),
                parent_only,
            });
        });
        Self(file)
    }
}

// A forked child entering a fresh interpreter never returns to its old stack.
// Release its registered close-on-exec files before checking for foreign fds.
pub(super) fn close_in_script_child() {
    close_inherited_files(true);
}

fn close_inherited_files(all: bool) {
    PRIVATE.with_borrow_mut(|files| {
        files.retain(|entry| {
            if !all && !entry.parent_only {
                return true;
            }
            if let Some(file) = entry.slot.upgrade() {
                file.borrow_mut().take();
            }
            false
        });
    });
}

pub(super) fn duplicate_except(
    fd: RawFd,
    minimum: RawFd,
    reserved: impl Fn(RawFd) -> bool,
) -> io::Result<File> {
    duplicate_skipping(fd, minimum, |n| reserved(n).then_some(n))
}

pub(super) fn duplicate_skipping(
    fd: RawFd,
    mut minimum: RawFd,
    reserved_end: impl Fn(RawFd) -> Option<RawFd>,
) -> io::Result<File> {
    loop {
        let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, minimum) };
        if copy < 0 {
            return Err(io::Error::last_os_error());
        }
        let file = unsafe { File::from_raw_fd(copy) };
        let Some(end) = reserved_end(copy) else {
            return Ok(file);
        };
        minimum = end
            .checked_add(1)
            .ok_or_else(|| io::Error::from_raw_os_error(libc::EMFILE))?;
    }
}

fn duplicate_high(fd: RawFd, reserved: impl Fn(RawFd) -> bool) -> io::Result<File> {
    let mut last_err = None;
    for &min in PRIVATE_FD_STEPS {
        match duplicate_except(fd, min, &reserved) {
            Ok(file) => return Ok(file),
            Err(err) => last_err = Some(err),
        }
    }
    Err(last_err.unwrap())
}

// Report whether relocation already closed a reserved descriptor.
pub(super) fn protect(reserved: impl Fn(RawFd) -> bool) -> io::Result<bool> {
    PRIVATE.with_borrow(|files| {
        let mut moved = false;
        for file in files.iter().filter_map(|entry| entry.slot.upgrade()) {
            let current = file.borrow().as_ref().unwrap().as_raw_fd();
            if reserved(current) {
                let copy = duplicate_high(current, &reserved)?;
                *file.borrow_mut() = Some(copy);
                moved = true;
            }
        }
        Ok(moved)
    })
}

pub(crate) fn is_private(fd: RawFd) -> bool {
    fd >= FIRST_NONSTANDARD
        && PRIVATE.with_borrow(|entries| {
            entries
                .iter()
                .filter_map(|entry| entry.slot.upgrade())
                .any(|f| f.borrow().as_ref().unwrap().as_raw_fd() == fd)
        })
}

impl AsRawFd for PrivateFile {
    fn as_raw_fd(&self) -> RawFd {
        self.0.borrow().as_ref().unwrap().as_raw_fd()
    }
}
impl Read for PrivateFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.0.borrow_mut().as_mut().unwrap().read(buf);
        match read {
            // Buffered readers retry Interrupted, and the writer of a FIFO or
            // process substitution may never finish.
            Err(e)
                if e.kind() == io::ErrorKind::Interrupted
                    && crate::traps::terminating_signal().is_some() =>
            {
                Err(io::Error::other(e))
            }
            read => read,
        }
    }
}
impl Seek for PrivateFile {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.0.borrow_mut().as_mut().unwrap().seek(pos)
    }
}
