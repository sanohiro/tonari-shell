use super::{External, Redirect, Target};
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};

fn check(code: libc::c_int) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code))
    }
}

pub(super) fn dup_source(r: &Redirect) -> Option<RawFd> {
    if r.target != Target::Duplicate || !(0..=2).contains(&r.fd) {
        return None;
    }
    match r.word.as_str() {
        "0" if r.fd != 0 => Some(0),
        "1" if r.fd != 1 => Some(1),
        "2" if r.fd != 2 => Some(2),
        // Only an ordinary inherited descriptor survives exec.
        n => n
            .parse()
            .ok()
            .filter(|&fd| fd > 2 && unsafe { libc::fcntl(fd, libc::F_GETFD) } == 0),
    }
}

struct Attributes(MaybeUninit<libc::posix_spawnattr_t>);

impl Attributes {
    fn new() -> io::Result<Self> {
        let mut raw = MaybeUninit::uninit();
        unsafe {
            check(libc::posix_spawnattr_init(raw.as_mut_ptr()))?;
        }
        Ok(Self(raw))
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe {
            libc::posix_spawnattr_destroy(self.0.as_mut_ptr());
        }
    }
}

pub(super) struct FileActions(MaybeUninit<libc::posix_spawn_file_actions_t>);

impl FileActions {
    pub(super) fn stdin(input: &OwnedFd) -> io::Result<Self> {
        let mut actions = Self::new()?;
        actions.dup(input.as_raw_fd(), 0)?;
        Ok(actions)
    }

    fn dup(&mut self, src: RawFd, dest: RawFd) -> io::Result<()> {
        unsafe {
            check(libc::posix_spawn_file_actions_adddup2(
                self.0.as_mut_ptr(),
                src,
                dest,
            ))
        }
    }

    fn new() -> io::Result<Self> {
        let mut raw = MaybeUninit::uninit();
        unsafe {
            check(libc::posix_spawn_file_actions_init(raw.as_mut_ptr()))?;
        }
        Ok(Self(raw))
    }
}

impl Drop for FileActions {
    fn drop(&mut self) {
        unsafe {
            libc::posix_spawn_file_actions_destroy(self.0.as_mut_ptr());
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum ScriptProcess {
    Child,
    Replace,
    Orphaned { forked: bool },
}

pub(super) fn missing_image(shell: &std::ffi::CStr) -> bool {
    use std::os::unix::ffi::OsStrExt;
    shell.to_bytes().is_empty()
        || std::fs::metadata(std::ffi::OsStr::from_bytes(shell.to_bytes()))
            .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
}

impl External {
    pub(super) fn spawn_redirected(
        &self,
        session: &crate::Session,
        redirects: &[Redirect],
        opened: Option<(RawFd, &OwnedFd)>,
        input: Option<&OwnedFd>,
        output: Option<&OwnedFd>,
    ) -> io::Result<libc::pid_t> {
        let mut actions = FileActions::new()?;
        // The original pipe ends are close-on-exec and above fd 2.
        for (pipe, dest) in [(input, 0), (output, 1)] {
            if let Some(fd) = pipe {
                actions.dup(fd.as_raw_fd(), dest)?;
            }
        }
        let copies = if let Some((dest, fd)) = opened {
            actions.dup(fd.as_raw_fd(), dest)?;
            &redirects[1..]
        } else {
            redirects
        };
        for r in copies {
            let from = dup_source(r).ok_or_else(|| io::Error::from_raw_os_error(libc::EINVAL))?;
            actions.dup(from, r.fd)?;
        }
        self.spawn_resolved(Some(&actions.0), Some(session), Default::default())
    }

    pub(super) fn spawn_path(&self) -> io::Result<&std::ffi::CStr> {
        Ok(match &self.search_paths {
            Some(paths) => paths
                .first()
                .map(|p| p.as_c_str())
                .ok_or_else(|| io::Error::from_raw_os_error(libc::ENOENT))?,
            None => &self.program,
        })
    }

    pub(super) fn spawn_image(&self, actions: &FileActions) -> io::Result<libc::pid_t> {
        self.spawn_resolved(Some(&actions.0), None, Default::default())
    }

    pub(super) fn spawn_resolved(
        &self,
        actions: Option<&MaybeUninit<libc::posix_spawn_file_actions_t>>,
        session: Option<&crate::Session>,
        launch: crate::jobs::Launch,
    ) -> io::Result<libc::pid_t> {
        let path = self.spawn_path()?;
        let spawn_with = |attributes| unsafe {
            let pointers = self.environment_for(path);
            let env = pointers.as_ptr().cast();
            let spawn =
                |path: &std::ffi::CStr, argv: &[*const libc::c_char]| -> io::Result<libc::pid_t> {
                    let mut pid = 0;
                    check(libc::posix_spawn(
                        &mut pid,
                        path.as_ptr(),
                        actions.map_or(std::ptr::null(), MaybeUninit::as_ptr),
                        attributes,
                        argv.as_ptr().cast(),
                        env,
                    ))?;
                    Ok(pid)
                };
            match spawn(path, &self.argv) {
                Err(e) if e.raw_os_error() == Some(libc::ENOEXEC) => {
                    // A speculative capture retries in the substitution shell
                    // so scripts inherit its command hash and source location.
                    let Some(session) = session else {
                        return Err(e);
                    };
                    self.with_script(
                        path,
                        || Err(io::Error::from_raw_os_error(libc::ENOEXEC)),
                        |shell, args| {
                            if missing_image(shell) {
                                // Fork through ordinary stage setup to install the exact
                                // descriptor and process-group state before reentry.
                                return Err(io::Error::from_raw_os_error(libc::ENOEXEC));
                            }
                            if actions.is_none()
                                && launch.group.is_none()
                                && !launch.background
                                && let Some(pid) = self.start_script(
                                    session,
                                    path,
                                    shell,
                                    args,
                                    env.cast(),
                                    ScriptProcess::Child,
                                )
                            {
                                return Ok(pid);
                            }
                            let depth = session.subshell_depth
                                + u32::from(launch.background && launch.single);
                            super::hash::image::launch(session, depth, args, |argv| {
                                spawn(shell, argv)
                            })
                        },
                    )
                }
                result => result,
            }
        };
        let Some(group) = launch.group else {
            return spawn_with(std::ptr::null());
        };
        let mut attr = Attributes::new()?;
        unsafe {
            check(libc::posix_spawnattr_setpgroup(attr.0.as_mut_ptr(), group))?;
            let flags = libc::POSIX_SPAWN_SETPGROUP;
            #[cfg(target_os = "macos")]
            let flags = if launch.spawn_terminal().is_some() {
                flags | libc::POSIX_SPAWN_START_SUSPENDED
            } else {
                flags
            };
            check(libc::posix_spawnattr_setflags(
                attr.0.as_mut_ptr(),
                flags as _,
            ))?;
            spawn_with(attr.0.as_ptr())
        }
    }
    // A plain ENOEXEC command can reuse its process image for a fresh interpreter.
    // Use exec for managed jobs, other environment changes and inherited runtime
    // state that needs an actual image transition.
    pub(super) fn start_script(
        &self,
        session: &crate::Session,
        path: &std::ffi::CStr,
        shell: &std::ffi::CStr,
        args: &[*const libc::c_char],
        env: *const *const libc::c_char,
        process: ScriptProcess,
    ) -> Option<libc::pid_t> {
        use std::ffi::{OsStr, OsString};
        use std::io::Write;
        use std::os::unix::ffi::OsStrExt;

        thread_local! {
            static REENTERED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        }
        // A nested fallback must release the previous interpreter stack,
        // including when a child would inherit that stack through fork.
        if REENTERED.get() {
            return None;
        }
        let orphaned = matches!(process, ScriptProcess::Orphaned { .. });
        if crate::editor::preview::active()
            || !orphaned
                && (session.interactive || session.traps.active() || session.traps.in_action())
        {
            return None;
        }
        let clear = self.environment == super::external::ChildEnvironment::Empty;
        let loader = |name: &[u8]| name.starts_with(b"DYLD_") || name.starts_with(b"LD_");
        if self.env.changes().any(|(name, _)| {
            if orphaned {
                loader(name.as_bytes())
            } else {
                !matches!(name, "SHLVL" | "PATH" | "PWD" | "OLDPWD")
            }
        }) || (clear
            && (!orphaned || std::env::vars_os().any(|(name, _)| loader(name.as_bytes()))))
        {
            return None;
        }
        // An edited read can start a probe even in a noninteractive script.
        // Both fork and in-process replacement need sole access to runtime state.
        crate::editor::probe::join_workers();
        let _ = std::io::stdout().flush();
        if process == ScriptProcess::Child {
            let pid = unsafe { libc::fork() };
            if pid != 0 {
                return (pid > 0).then_some(pid);
            }
            super::fd::close_in_script_child();
        }
        if orphaned {
            // From here on this process is committed to replacing the old
            // interpreter. No editor thread may still be using its environment.
            super::fd::close_in_script_child();
            if close_on_exec_fds(true) {
                diagnostic!("cannot close descriptors for script interpreter");
                unsafe {
                    libc::_exit(126);
                }
            }
            for (_, sig) in crate::traps::signals().filter(|(_, n)| *n > 0) {
                crate::traps::reset_caught_signals(&[sig]);
            }
            crate::traps::adopt_child_disposition();
        } else if close_on_exec_fds(false) {
            if process == ScriptProcess::Replace {
                return None;
            }
            let _ = super::hash::image::launch(session, session.subshell_depth, args, |argv| {
                unsafe { libc::execve(shell.as_ptr(), argv.as_ptr(), env) };
                Err::<(), _>(io::Error::last_os_error())
            });
            unsafe { libc::_exit(126) }
        }
        REENTERED.set(true);
        if clear {
            for (name, _) in std::env::vars_os() {
                unsafe { std::env::remove_var(name) };
            }
        }
        // These variables are read by the fresh interpreter. Other changes
        // may need the dynamic loader or a new native runtime.
        for (name, value) in self.env.changes() {
            match value {
                Some(value) => unsafe { std::env::set_var(name, value) },
                None => unsafe { std::env::remove_var(name) },
            }
        }
        if self.environment.export_command_path() {
            unsafe { std::env::set_var("_", OsStr::from_bytes(path.to_bytes())) };
        }
        crate::pattern::reenter_script();
        let mut argv = [
            OsString::from("tonari"),
            OsString::from("--"),
            OsStr::from_bytes(path.to_bytes()).into(),
        ]
        .into_iter()
        .chain(
            self.argument_bytes
                .split_inclusive(|&b| b == 0)
                .map(|word| OsStr::from_bytes(&word[..word.len() - 1]).to_owned()),
        );
        // A dedicated externals-only stage adds an implementation fork. The
        // script observes the caller's shell scope, as in ordinary ENOEXEC.
        let stage = matches!(process, ScriptProcess::Orphaned { forked: true })
            && self.environment != super::external::ChildEnvironment::AsyncCommand;
        let depth = session.subshell_depth.saturating_sub(u32::from(stage));
        let status = crate::invoke(&mut argv, Some((session.hashes.clone(), depth)));
        let _ = std::io::stdout().flush();
        unsafe { libc::_exit(i32::from(status)) }
    }
}

fn close_on_exec_fds(close: bool) -> bool {
    let visit = |fd| {
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        if flags < 0 {
            io::Error::last_os_error().raw_os_error() != Some(libc::EBADF)
        } else {
            flags & libc::FD_CLOEXEC != 0 && (!close || unsafe { libc::close(fd) } < 0)
        }
    };
    #[cfg(target_os = "macos")]
    {
        // Darwin can enumerate even when no directory descriptor is available.
        // The table includes open descriptors above a subsequently lowered limit.
        let mut entries = Vec::<libc::proc_fdinfo>::with_capacity(32);
        loop {
            let Ok(bytes) = i32::try_from(entries.capacity() * size_of::<libc::proc_fdinfo>())
            else {
                return true;
            };
            let n = unsafe {
                // libproc returns zero for both an empty table and an error.
                *libc::__error() = 0;
                libc::proc_pidinfo(
                    libc::getpid(),
                    libc::PROC_PIDLISTFDS,
                    0,
                    entries.as_mut_ptr().cast(),
                    bytes,
                )
            };
            if n == 0 {
                return io::Error::last_os_error().raw_os_error() != Some(0);
            }
            if n < 0 || n > bytes || n % libc::PROC_PIDLISTFD_SIZE != 0 {
                return true;
            }
            if n < bytes {
                unsafe { entries.set_len((n / libc::PROC_PIDLISTFD_SIZE) as usize) };
                return entries.into_iter().any(|entry| visit(entry.proc_fd));
            }
            if entries.try_reserve_exact(entries.capacity() * 2).is_err() {
                return true;
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        fn enumerate(path: &str) -> io::Result<Vec<RawFd>> {
            let mut fds = Vec::new();
            for entry in std::fs::read_dir(path)? {
                if let Some(fd) = entry?.file_name().to_str().and_then(|s| s.parse().ok()) {
                    fds.push(fd);
                }
            }
            Ok(fds)
        }
        // A soft or hard RLIMIT_NOFILE can be lower than an already open fd.
        // Without either descriptor directory a partial scan cannot certify closure.
        enumerate("/proc/self/fd")
            .or_else(|_| enumerate("/dev/fd"))
            .map_or(true, |fds| fds.into_iter().any(visit))
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn inherited_env() -> *const *mut libc::c_char {
    unsafe { *libc::_NSGetEnviron() }
}

#[cfg(target_os = "linux")]
pub(crate) fn inherited_env() -> *const *mut libc::c_char {
    unsafe extern "C" {
        static environ: *mut *mut libc::c_char;
    }
    unsafe { environ }
}
