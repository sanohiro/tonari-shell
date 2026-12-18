//! libSystem calls that have an equivalent among symbols already imported.
//!
//! dyld binds every imported symbol when a process starts, about 52,000
//! instructions (5 µs on an M1) each, and a main executable outside the OS
//! has no prebuilt closure. Each function here removes one import on Darwin
//! and keeps the libc definition on other targets, where linking is static.

#[cfg(not(target_os = "macos"))]
pub(crate) use libc::{
    getpgrp, isatty, raise, sigaddset, sigdelset, sigemptyset, sigfillset, sigismember,
    sigprocmask, tcgetattr, tcgetpgrp, tcsetattr, tcsetpgrp, time,
};

#[cfg(target_os = "macos")]
pub(crate) use darwin::*;

#[cfg(target_os = "macos")]
mod darwin {
    use libc::{c_int, pid_t, sigset_t, termios, time_t};

    fn fail(error: c_int) -> c_int {
        unsafe { *libc::__error() = error };
        -1
    }

    // <sys/signal.h> defines the set as one 32-bit mask and these as macros.
    fn bit(signal: c_int) -> sigset_t {
        if (1..=32).contains(&signal) {
            1 << (signal - 1)
        } else {
            0
        }
    }

    pub(crate) unsafe fn sigemptyset(set: *mut sigset_t) -> c_int {
        unsafe { *set = 0 };
        0
    }

    pub(crate) unsafe fn sigfillset(set: *mut sigset_t) -> c_int {
        unsafe { *set = !0 };
        0
    }

    pub(crate) unsafe fn sigaddset(set: *mut sigset_t, signal: c_int) -> c_int {
        unsafe { *set |= bit(signal) };
        0
    }

    pub(crate) unsafe fn sigdelset(set: *mut sigset_t, signal: c_int) -> c_int {
        unsafe { *set &= !bit(signal) };
        0
    }

    pub(crate) unsafe fn sigismember(set: *const sigset_t, signal: c_int) -> c_int {
        c_int::from(unsafe { *set } & bit(signal) != 0)
    }

    // Both names enter the same system call. This one reports errno directly.
    pub(crate) unsafe fn sigprocmask(
        how: c_int,
        set: *const sigset_t,
        old: *mut sigset_t,
    ) -> c_int {
        match unsafe { libc::pthread_sigmask(how, set, old) } {
            0 => 0,
            error => fail(error),
        }
    }

    pub(crate) unsafe fn raise(signal: c_int) -> c_int {
        match unsafe { libc::pthread_kill(libc::pthread_self(), signal) } {
            0 => 0,
            error => fail(error),
        }
    }

    pub(crate) unsafe fn getpgrp() -> pid_t {
        unsafe { libc::getpgid(0) }
    }

    pub(crate) unsafe fn time(out: *mut time_t) -> time_t {
        let mut now = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        unsafe {
            libc::clock_gettime(libc::CLOCK_REALTIME, &mut now);
            if !out.is_null() {
                *out = now.tv_sec;
            }
        }
        now.tv_sec
    }

    // The terminal functions are these ioctl requests in Libc's termios.c.
    pub(crate) unsafe fn tcgetattr(fd: c_int, modes: *mut termios) -> c_int {
        unsafe { libc::ioctl(fd, libc::TIOCGETA, modes) }
    }

    pub(crate) unsafe fn tcsetattr(fd: c_int, action: c_int, modes: *const termios) -> c_int {
        let request = match action {
            libc::TCSANOW => libc::TIOCSETA,
            libc::TCSADRAIN => libc::TIOCSETAW,
            libc::TCSAFLUSH => libc::TIOCSETAF,
            _ => return fail(libc::EINVAL),
        };
        unsafe { libc::ioctl(fd, request, modes) }
    }

    pub(crate) unsafe fn tcgetpgrp(fd: c_int) -> pid_t {
        let mut group: pid_t = 0;
        if unsafe { libc::ioctl(fd, libc::TIOCGPGRP, &mut group) } < 0 {
            return -1;
        }
        group
    }

    pub(crate) unsafe fn tcsetpgrp(fd: c_int, group: pid_t) -> c_int {
        unsafe { libc::ioctl(fd, libc::TIOCSPGRP, &group) }
    }

    pub(crate) unsafe fn isatty(fd: c_int) -> c_int {
        let mut modes = std::mem::MaybeUninit::<termios>::uninit();
        c_int::from(unsafe { tcgetattr(fd, modes.as_mut_ptr()) } == 0)
    }
}
