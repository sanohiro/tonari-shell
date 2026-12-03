use super::*;

// The platform constants differ between Darwin and Linux. Keep one numeric
// order for kill, trap and compgen without sorting or allocating on first use.
const fn by_number<const N: usize>(mut signals: [(&str, i32); N]) -> [(&str, i32); N] {
    let mut end = 1;
    while end < N {
        let mut i = end;
        while i > 0 && signals[i - 1].1 > signals[i].1 {
            signals.swap(i - 1, i);
            i -= 1;
        }
        end += 1;
    }
    signals
}

const SIGNALS: &[(&str, i32)] = &by_number([
    ("EXIT", 0),
    ("HUP", libc::SIGHUP),
    ("INT", libc::SIGINT),
    ("QUIT", libc::SIGQUIT),
    ("ILL", libc::SIGILL),
    ("TRAP", libc::SIGTRAP),
    ("ABRT", libc::SIGABRT),
    ("BUS", libc::SIGBUS),
    #[cfg(target_os = "macos")]
    ("EMT", libc::SIGEMT),
    #[cfg(target_os = "macos")]
    ("INFO", libc::SIGINFO),
    ("FPE", libc::SIGFPE),
    ("KILL", libc::SIGKILL),
    ("USR1", libc::SIGUSR1),
    ("SEGV", libc::SIGSEGV),
    ("USR2", libc::SIGUSR2),
    ("PIPE", libc::SIGPIPE),
    ("ALRM", libc::SIGALRM),
    ("TERM", libc::SIGTERM),
    ("CHLD", libc::SIGCHLD),
    ("CONT", libc::SIGCONT),
    ("STOP", libc::SIGSTOP),
    ("TSTP", libc::SIGTSTP),
    ("TTIN", libc::SIGTTIN),
    ("TTOU", libc::SIGTTOU),
    ("URG", libc::SIGURG),
    ("XCPU", libc::SIGXCPU),
    ("XFSZ", libc::SIGXFSZ),
    ("VTALRM", libc::SIGVTALRM),
    ("PROF", libc::SIGPROF),
    ("WINCH", libc::SIGWINCH),
    ("IO", libc::SIGIO),
    ("SYS", libc::SIGSYS),
    #[cfg(target_os = "linux")]
    ("PWR", libc::SIGPWR),
    #[cfg(target_os = "linux")]
    ("STKFLT", libc::SIGSTKFLT),
]);

pub(crate) fn signals() -> impl Iterator<Item = (&'static str, i32)> {
    let signals = SIGNALS.iter().copied();
    #[cfg(target_os = "linux")]
    {
        static REALTIME: std::sync::LazyLock<Vec<(String, i32)>> = std::sync::LazyLock::new(|| {
            let (low, high) = (libc::SIGRTMIN(), libc::SIGRTMAX());
            (low..=high)
                .map(|n| {
                    let name = if n == low {
                        "RTMIN".into()
                    } else if n == high {
                        "RTMAX".into()
                    } else if n - low <= high - n {
                        format!("RTMIN+{}", n - low)
                    } else {
                        format!("RTMAX-{}", high - n)
                    };
                    (name, n)
                })
                .collect()
        });
        signals.chain(
            std::iter::once_with(|| REALTIME.iter())
                .flatten()
                .map(|(name, n)| (name.as_str(), *n)),
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        signals
    }
}

// Present the same numeric table to both signal-name builtins. Programs
// commonly extract the first column or parse several entries on one line.
pub(crate) fn print_signal_table(out: &mut dyn Write) -> io::Result<()> {
    static TABLE: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        use std::fmt::Write;
        let mut table = String::new();
        for (i, (name, n)) in signals().filter(|s| s.1 != 0).enumerate() {
            let separator = if i % 5 == 4 { '\n' } else { '\t' };
            write!(table, "{n:2}) SIG{name}{separator}").unwrap();
        }
        if !table.ends_with('\n') {
            table.push('\n');
        }
        table
    });
    out.write_all(TABLE.as_bytes())
}

pub(crate) fn number(s: &str) -> Option<i32> {
    // kill -0 is a process existence probe and needs no signal table lookup.
    if s == "0" {
        return Some(0);
    }
    if s.eq_ignore_ascii_case("SIGEXIT") {
        return None;
    }
    let number = crate::builtins::integer_in_range::<i32>(s);
    let s = s
        .get(..3)
        .filter(|prefix| prefix.eq_ignore_ascii_case("SIG"))
        .map_or(s, |_| &s[3..]);
    let known = signals()
        .find(|(name, n)| s.eq_ignore_ascii_case(name) || number == Some(*n))
        .map(|s| s.1);
    #[cfg(target_os = "linux")]
    if known.is_none()
        && let Some((prefix, offset)) = s.as_bytes().split_at_checked(6)
    {
        let (low, high) = (libc::SIGRTMIN(), libc::SIGRTMAX());
        let delta = crate::builtins::integer_in_range::<u32>(std::str::from_utf8(offset).ok()?)?;
        if delta > (high - low) as u32 {
            return None;
        }
        if prefix.eq_ignore_ascii_case(b"RTMIN+") {
            return Some(low + delta as i32);
        }
        if prefix.eq_ignore_ascii_case(b"RTMAX-") {
            return Some(high - delta as i32);
        }
    }
    known
}
