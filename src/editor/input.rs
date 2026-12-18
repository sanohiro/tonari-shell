use super::{Action, Binding, Keymap, Session, next, previous};
use std::collections::VecDeque;
use std::io::{self, Write};
use std::os::fd::RawFd;

use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) static RESIZED: AtomicBool = AtomicBool::new(false);

extern "C" fn resized(_: libc::c_int) {
    RESIZED.store(true, Ordering::Relaxed);
}

fn watch_resize() {
    static INSTALLED: AtomicBool = AtomicBool::new(false);
    if INSTALLED.load(Ordering::Relaxed) {
        return;
    }
    unsafe {
        let mut previous = std::mem::zeroed::<libc::sigaction>();
        if libc::sigaction(libc::SIGWINCH, std::ptr::null(), &mut previous) == 0
            && previous.sa_sigaction == libc::SIG_DFL
        {
            previous.sa_sigaction = resized as *const () as usize;
            previous.sa_flags = 0;
            if libc::sigaction(libc::SIGWINCH, &previous, std::ptr::null_mut()) == 0 {
                INSTALLED.store(true, Ordering::Relaxed);
            }
        }
    }
}

pub(super) struct Terminal {
    original: libc::termios,
    bracketed_paste: bool,
    _signals: Option<crate::traps::TerminalSignals>,
}

impl Terminal {
    pub(super) fn enter(session: &Session) -> io::Result<Self> {
        watch_resize();
        let bracketed = session.bindings.paste();
        let mut old = unsafe { std::mem::zeroed::<libc::termios>() };
        if unsafe { crate::sys::tcgetattr(0, &mut old) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut new = old;
        new.c_lflag &= !(libc::ICANON | libc::ECHO | libc::IEXTEN);
        new.c_iflag &= !(libc::IXON | libc::ICRNL);
        new.c_cc[libc::VSUSP] = libc::_POSIX_VDISABLE as _;
        new.c_cc[libc::VMIN] = 0;
        new.c_cc[libc::VTIME] = 0;
        // An interactive shell with job control already handles these signals.
        let signals = if session.interactive && session.jobs.controlling() {
            None
        } else {
            Some(crate::traps::TerminalSignals::new(0, old, bracketed)?)
        };
        if unsafe { crate::sys::tcsetattr(0, libc::TCSANOW, &new) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let term = Self {
            original: old,
            bracketed_paste: bracketed,
            _signals: signals,
        };
        if bracketed {
            io::stderr().write_all(b"\x1b[?2004h")?;
        }
        Ok(term)
    }
}
impl Drop for Terminal {
    fn drop(&mut self) {
        if self.bracketed_paste {
            let _ = io::stderr().write_all(b"\x1b[?2004l");
        }
        unsafe {
            crate::sys::tcsetattr(0, libc::TCSANOW, &self.original);
        }
    }
}

fn byte() -> io::Result<Option<u8>> {
    let mut key = [0u8];
    loop {
        match crate::terminal_read(&mut key, true, true) {
            Ok(n) => return Ok((n == 1).then_some(key[0])),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
            Err(e) => return Err(e),
        }
    }
}

// During a bounded scan, avoid registering an idle poll waiter on every
// chunk. Callers still poll at the boundary for hangups and on ioctl failure.
pub(super) fn may_have_input() -> bool {
    let mut queued: libc::c_int = 0;
    unsafe { libc::ioctl(0, libc::FIONREAD, &mut queued) < 0 || queued > 0 }
}

pub(crate) fn poll_readable(fd: RawFd, ms: i32) -> bool {
    let mut p = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    unsafe { libc::poll(&mut p, 1, ms) > 0 }
}

// Both the key-sequence timer and a containing read -t can bound the wait.
// Atomically check pending signals before allowing the kernel to sleep.
pub(super) fn wait_for_key(session: &Session, millis: i32) -> io::Result<bool> {
    let delay = (millis > 0).then(|| std::time::Duration::from_millis(millis as u64));
    let remaining = crate::remaining_input_time();
    let wait = match (delay, remaining) {
        (Some(d), Some(t)) => Some(t.min(d)),
        (d, t) => d.or(t),
    };
    let ready = crate::traps::wait_readable(0, wait, Some(&session.traps))?;
    if !ready && remaining.is_some() && remaining == wait {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(ready)
}

const PASTE_END: &[u8; 6] = b"\x1b[201~";

fn paste_end_prefix(data: &[u8]) -> u8 {
    (1..PASTE_END.len())
        .rev()
        .find(|&len| data.ends_with(&PASTE_END[..len]))
        .unwrap_or(0) as u8
}

// The terminal's interrupt character flushes the tty queue. When a paste
// contains that byte, the start marker is lost before the editor reads it and
// the rest of the paste arrives as if typed. An end marker without a start
// identifies that remainder: drop it through the marker instead of running it.
// Input before any marker, such as a scripted Ctrl-C and command, is kept,
// and so is a whole paste that follows the interrupt. Kept bytes go back to
// the terminal, where the command started next can read them; the result
// holds any the terminal refused, for the editor's own queue.
// `queued` holds bytes the editor read ahead and has not handled yet.
#[must_use]
pub(super) fn drop_interrupted_paste(session: &Session, queued: Vec<u8>) -> Vec<u8> {
    crate::take_terminal_flush();
    if !session.bindings.paste() || session.editor_discard_paste.is_some() {
        return queued;
    }
    const LIMIT: usize = 1 << 20;
    const PASTE_START: &[u8; 6] = b"\x1b[200~";
    // The first marker decides: a start begins a complete paste, and an end
    // closes the remainder of the interrupted one.
    let decide = |seen: &mut Vec<u8>, from: usize| {
        let at = from
            + seen[from..]
                .windows(PASTE_END.len())
                .position(|window| window == PASTE_END || window == PASTE_START)?;
        if seen[at..].starts_with(PASTE_END) {
            seen.drain(..at + PASTE_END.len());
        }
        Some(())
    };
    let mut seen = queued;
    let mut chunk = [0u8; 4096];
    // The writer can still be queuing the rest of the packet when the signal
    // arrives on another CPU, so wait briefly for it, within any read -t
    // deadline. Input that arrives later was typed or sent after the
    // interrupt: leave it in the terminal. Where nothing read can go back,
    // take only what is already queued.
    let window = if can_give_back() { 10 } else { 0 };
    let window =
        crate::remaining_input_time().map_or(window, |left| window.min(left.as_millis() as i32));
    let end = std::time::Instant::now() + std::time::Duration::from_millis(window as u64);
    let left = || {
        end.saturating_duration_since(std::time::Instant::now())
            .as_millis() as i32
    };
    if decide(&mut seen, 0).is_none() {
        while seen.len() < LIMIT && poll_readable(0, left()) {
            let n = unsafe { libc::read(0, chunk.as_mut_ptr().cast(), chunk.len()) };
            if n <= 0 {
                break;
            }
            let from = seen.len().saturating_sub(PASTE_END.len() - 1);
            seen.extend_from_slice(&chunk[..n as usize]);
            if decide(&mut seen, from).is_some() {
                break;
            }
        }
    }
    // The scan read until the terminal was quiet, so the bytes go back in
    // their order, including those the editor read ahead.
    give_back(seen)
}

// Linux can refuse TIOCSTI to everyone without CAP_SYS_ADMIN.
fn can_give_back() -> bool {
    #[cfg(target_os = "linux")]
    {
        static ALLOWED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ALLOWED.get_or_init(|| {
            let root = unsafe { libc::geteuid() } == 0;
            root || !matches!(
                std::fs::read("/proc/sys/dev/tty/legacy_tiocsti").as_deref(),
                Ok([b'0', ..])
            )
        })
    }
    #[cfg(not(target_os = "linux"))]
    true
}

// TIOCSTI queues each byte as terminal input again. A byte that would raise
// a signal again stays with the editor, and so does everything when the
// kernel refuses the request, as Linux can be configured to.
fn give_back(bytes: Vec<u8>) -> Vec<u8> {
    let mut modes = unsafe { std::mem::zeroed::<libc::termios>() };
    if bytes.is_empty() || unsafe { crate::sys::tcgetattr(0, &mut modes) } < 0 {
        return bytes;
    }
    let signals = [libc::VINTR, libc::VQUIT, libc::VSUSP].map(|at| modes.c_cc[at]);
    if bytes.iter().any(|byte| signals.contains(byte)) {
        return bytes;
    }
    for (at, byte) in bytes.iter().enumerate() {
        if unsafe { libc::ioctl(0, libc::TIOCSTI as _, byte) } < 0 {
            return bytes[at..].to_vec();
        }
    }
    Vec::new()
}

#[derive(Default)]
pub(super) struct Keys {
    pub(super) queued: VecDeque<u8>,
    expansions: usize,
    continuing_burst: bool,
    pub(super) anchor_history: bool,
    pub(super) binding_key: u8,
    paste: Option<Vec<u8>>,
    pub(super) discard_end: Option<u8>,
    sequence: Vec<u8>,
}

impl Keys {
    // Bound one frame of committed text. Stop at control keys even within this budget.
    pub(super) const BURST_BYTES: usize = 4096;
    pub(super) const FIRST_FRAME_BYTES: usize = 256;
    pub(super) const MAX_QUEUED_BYTES: usize = 64 * 1024;
    const MAX_MACRO_EXPANSIONS: usize = 64;

    pub(super) fn new(queued: VecDeque<u8>) -> Self {
        Self {
            queued,
            ..Self::default()
        }
    }

    pub(super) fn can_replay(&self, session: &Session) -> bool {
        self.queued.front().is_some_and(|&b| {
            let width = match b {
                8 | 32..=127 => 1,
                _ => match multibyte_width(b) {
                    Some(width) => width,
                    None => return false,
                },
            };
            self.queued.len() >= width && !session.bindings.custom_start(b)
        })
    }

    pub(super) fn expand_macro(&mut self, seq: &[u8]) -> io::Result<()> {
        self.expansions += 1;
        if self.expansions > Self::MAX_MACRO_EXPANSIONS
            || self.queued.len().saturating_add(seq.len()) > Self::MAX_QUEUED_BYTES
        {
            self.queued.clear();
            io::stderr().write_all(b"\x07")?;
        } else {
            self.unread(seq);
        }
        Ok(())
    }

    pub(super) fn input_pending(&self) -> bool {
        !self.queued.is_empty()
            || poll_readable(0, 0)
            || crate::INTERRUPTED.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub(super) fn get(&mut self) -> io::Result<Option<u8>> {
        let key = if let Some(key) = self.queued.pop_front() {
            Some(key)
        } else {
            self.expansions = 0;
            self.continuing_burst = false;
            byte()?
        };
        // This key may have arrived after an interrupt that the editor has
        // not handled yet. Keep it for that handling, which decides whether
        // it belongs to a canceled paste.
        if let Some(key) = key
            && crate::terminal_flushed()
        {
            self.queued.push_front(key);
            return Err(io::ErrorKind::Interrupted.into());
        }
        Ok(key)
    }

    // After canceling a split paste, later packets still belong to the
    // canceled edit. Read through its end marker without growing a buffer.
    pub(super) fn discard_paste(&mut self) -> io::Result<()> {
        while let Some(byte) = self.get()? {
            let matched = self.discard_end.unwrap();
            let next = if byte == PASTE_END[usize::from(matched)] {
                matched + 1
            } else {
                u8::from(byte == PASTE_END[0])
            };
            if usize::from(next) == PASTE_END.len() {
                break;
            }
            self.discard_end = Some(next);
        }
        self.discard_end = None;
        Ok(())
    }

    pub(super) fn pasting(&self) -> bool {
        self.paste.is_some()
    }

    // A later editor may receive the rest of this packet. Only the marker
    // prefix is needed after the caller has abandoned the pasted text.
    #[cold]
    pub(super) fn finish_failed_read(
        &mut self,
        session: &mut Session,
        result: io::Result<super::Input>,
    ) -> io::Result<super::Input> {
        let prefix = self
            .paste
            .as_deref()
            .map(paste_end_prefix)
            .or(self.discard_end);
        if prefix.is_some() {
            session.editor_discard_paste = prefix;
        }
        if prefix.is_some() || matches!(result, Ok(super::Input::Control(_))) {
            session.editor_queue = std::mem::take(&mut self.queued);
        } else if matches!(result, Ok(super::Input::Cancel)) {
            let queued = std::mem::take(&mut self.queued).into();
            session
                .editor_queue
                .extend(drop_interrupted_paste(session, queued));
        }
        result
    }

    // VMIN and VTIME are zero. Only consume bytes belonging to this edit:
    // a foreground child can read the terminal immediately after accept-line.
    fn immediate(&mut self) -> Option<u8> {
        if let Some(b) = self.queued.pop_front() {
            return Some(b);
        }
        let mut b = 0u8;
        if unsafe { libc::read(0, std::ptr::addr_of_mut!(b).cast(), 1) } == 1 {
            self.expansions = 0;
            Some(b)
        } else {
            None
        }
    }

    // A terminal repeat or macro may deliver several completed motions at once.
    // Stop before a partial escape, custom binding, or suggestion-accepting Right.
    pub(super) fn motion_burst(
        &mut self,
        text: &str,
        mut cursor: usize,
        session: &Session,
    ) -> usize {
        if session.bindings.map != Keymap::Emacs {
            return cursor;
        }
        for _ in 0..64 {
            let Some(first) = self.immediate() else { break };
            let mut seq = [first, 0, 0];
            let mut len = 1;
            if first == 27
                && !session.bindings.custom_start(first)
                && let Some(b) = self.immediate()
            {
                seq[1] = b;
                len = 2;
                if matches!(b, b'[' | b'O')
                    && let Some(b) = self.immediate()
                {
                    seq[2] = b;
                    len = 3;
                }
            }
            match &seq[..len] {
                [2] if !session.bindings.custom_start(2) => cursor = previous(text, cursor),
                [6] if cursor < text.len() && !session.bindings.custom_start(6) => {
                    cursor = next(text, cursor)
                }
                [27, b'[' | b'O', b'D'] => cursor = previous(text, cursor),
                [27, b'[' | b'O', b'C'] if cursor < text.len() => cursor = next(text, cursor),
                other => {
                    self.unread(other);
                    break;
                }
            }
        }
        cursor
    }

    pub(super) fn character(&mut self, first: u8) -> io::Result<Option<char>> {
        if first.is_ascii() {
            return Ok(Some(char::from(first)));
        }
        let Some(width) = multibyte_width(first) else {
            return Ok(None);
        };
        let mut bytes = [first; 4];
        for index in 1..width {
            let b = if let Some(b) = self.immediate() {
                b
            } else {
                match self.get() {
                    Ok(Some(b)) => b,
                    Ok(None) => return Ok(None),
                    Err(e) => {
                        self.unread(&bytes[1..index]);
                        return Err(e);
                    }
                }
            };
            if b & 0xc0 != 0x80 {
                self.queued.push_front(b);
                return Ok(None);
            }
            bytes[index] = b;
        }
        Ok(std::str::from_utf8(&bytes[..width])
            .ok()
            .and_then(|s| s.chars().next()))
    }

    pub(super) fn append_burst(
        &mut self,
        first: u8,
        session: &Session,
        out: &mut String,
    ) -> io::Result<()> {
        let Some(c) = self.character(first)? else {
            return Ok(());
        };
        out.push(c);
        if session.bindings.map == Keymap::Command {
            return Ok(());
        }
        // Gather an immediately available run without waiting for more keys.
        // A bound keeps long streams responsive to signals and screen updates.
        let mut bytes = [0; Self::BURST_BYTES];
        let limit = if self.continuing_burst {
            bytes.len()
        } else {
            Self::FIRST_FRAME_BYTES
        };
        let mut n = 0;
        while n < limit {
            let Some(b) = self.immediate() else { break };
            if !session.bindings.literal_byte(b) {
                self.queued.push_front(b);
                break;
            }
            bytes[n] = b;
            n += 1;
        }
        // Paint the first packet promptly. Retain at most the next key so the
        // normal editor loop can coalesce the rest without reading past Enter.
        self.continuing_burst = n == limit;
        if self.continuing_burst
            && self.queued.is_empty()
            && let Some(b) = self.immediate()
        {
            self.queued.push_back(b);
        }
        let mut rest = &bytes[..n];
        loop {
            match std::str::from_utf8(rest) {
                Ok(text) => {
                    out.push_str(text);
                    break;
                }
                Err(e) => {
                    let (valid, tail) = rest.split_at(e.valid_up_to());
                    out.push_str(std::str::from_utf8(valid).unwrap());
                    if let Some(invalid) = e.error_len() {
                        rest = &tail[invalid..];
                    } else {
                        // Display the valid prefix before waiting for a split scalar.
                        self.unread(tail);
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn unread(&mut self, bytes: &[u8]) {
        for &key in bytes.iter().rev() {
            self.queued.push_front(key);
        }
    }

    // Only intercept a filter binding. Leave every other chord intact for
    // picker navigation, paste decoding or replay in the line editor.
    pub(super) fn filter_key(&mut self, first: u8, session: &Session) -> io::Result<bool> {
        let mut matched = usize::from(session.bindings.toggles_filter(&[first]));
        if !session.bindings.filter_prefix(&[first]) {
            return Ok(matched != 0);
        }
        let mut seq = vec![first];
        loop {
            let mut delay = session.bindings.timeout();
            if seq == [27] && !(1..=50).contains(&delay) {
                delay = 50;
            }
            let next = if let Some(key) = self.immediate() {
                Ok(Some(key))
            } else {
                wait_for_key(session, delay)
                    .and_then(|ready| if ready { self.get() } else { Ok(None) })
            };
            match next {
                Ok(Some(key)) => seq.push(key),
                Ok(None) => break,
                Err(e) => {
                    self.unread(&seq);
                    return Err(e);
                }
            }
            if session.bindings.toggles_filter(&seq) {
                matched = seq.len();
            }
            if !session.bindings.filter_prefix(&seq) {
                break;
            }
        }
        self.unread(&seq[matched.max(1)..]);
        Ok(matched != 0)
    }

    pub(super) fn binding(&mut self, first: u8, session: &Session) -> io::Result<Binding> {
        self.binding_key = first;
        if unbound_text(first, session) {
            return Ok(Binding::Edit(Action::Insert));
        }
        let fallback = if session.bindings.map != Keymap::Command && first >= 32 && first != 127 {
            Binding::Edit(Action::Insert)
        } else {
            Binding::Removed
        };
        let (exact, mut longer) = session.bindings.lookup(&[first]);
        if !longer {
            self.anchor_history = matches!(
                exact,
                Some(Binding::Edit(Action::PrefixUp | Action::PrefixDown))
            ) && session.bindings.explicit(&[first]);
            return Ok(exact.unwrap_or(fallback));
        }
        let mut seq = std::mem::take(&mut self.sequence);
        seq.clear();
        seq.push(first);
        let mut best = exact.map(|action| (1, action));
        while longer {
            // Consume one byte at a time; a foreground child owns later typeahead.
            let key = if let Some(key) = self.immediate() {
                key
            } else {
                let next = wait_for_key(session, session.bindings.timeout())
                    .and_then(|ready| if ready { self.get() } else { Ok(None) });
                match next {
                    Ok(Some(key)) => key,
                    Ok(None) => break,
                    Err(e) => {
                        self.unread(&seq[1..]);
                        return Err(e);
                    }
                }
            };
            seq.push(key);
            let (exact, prefix) = session.bindings.lookup(&seq);
            if let Some(action) = exact {
                best = Some((seq.len(), action));
            }
            longer = prefix;
        }
        let (len, action) = best.unwrap_or((1, fallback));
        self.anchor_history =
            matches!(action, Binding::Edit(Action::PrefixUp | Action::PrefixDown))
                && session.bindings.explicit(&seq[..len]);
        // Readline discards an unbound terminal key through the byte that
        // failed lookup. Explicit short bindings still retain their suffix.
        let unknown_terminal = len < seq.len()
            && seq.starts_with(b"\x1b")
            && matches!(seq.get(1), Some(b'[' | b'O'))
            && !session.bindings.explicit(&seq[..len]);
        if unknown_terminal {
            self.sequence = seq;
            return Ok(Binding::Removed);
        }
        self.unread(&seq[len..]);
        self.binding_key = seq[len - 1];
        self.sequence = seq;
        Ok(action)
    }

    // After the end marker one byte still belongs to the editor. It could be
    // Enter, so leave everything after that byte on the tty for the next reader.
    pub(super) fn resume_paste(
        &mut self,
        paint: &mut dyn FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<String> {
        let data = self.paste.get_or_insert_default();
        let mut matched = usize::from(paste_end_prefix(data));
        let mut chunk = [0; PASTE_END.len() + 1];
        let mut displayed = 0;
        const PREVIEW_INTERVAL: usize = 16 * 1024;
        let mut checkpoint = PREVIEW_INTERVAL;
        let mut painted_at = std::time::Instant::now();
        'paste: loop {
            if crate::INTERRUPTED.load(std::sync::atomic::Ordering::Relaxed)
                || crate::traps::input_interrupted()
            {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let available = data.len() - matched;
            if available >= checkpoint {
                checkpoint = available + PREVIEW_INTERVAL;
                if painted_at.elapsed() >= std::time::Duration::from_millis(16) {
                    paint(&data[..available])?;
                    displayed = available;
                    painted_at = std::time::Instant::now();
                }
            }
            let limit = chunk.len() - matched;
            let n = if self.queued.is_empty() {
                let immediate = unsafe { libc::read(0, chunk.as_mut_ptr().cast(), limit) };
                if immediate > 0 {
                    immediate as usize
                } else {
                    // A split packet may pause for an arbitrary time. Give a
                    // contiguous paste one short frame interval to resume.
                    if available > displayed && !poll_readable(0, 8) {
                        paint(&data[..available])?;
                        displayed = available;
                        painted_at = std::time::Instant::now();
                    }
                    match crate::terminal_read(&mut chunk[..limit], true, true) {
                        Ok(0) => break,
                        Ok(n) => n,
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => continue,
                        Err(e) => return Err(e),
                    }
                }
            } else {
                let n = limit.min(self.queued.len());
                for slot in &mut chunk[..n] {
                    *slot = self.queued.pop_front().unwrap();
                }
                n
            };
            data.extend_from_slice(&chunk[..n]);
            if matched == 0 && !chunk[..n].contains(&PASTE_END[0]) {
                continue;
            }
            for (i, &b) in chunk[..n].iter().enumerate() {
                matched = if b == PASTE_END[matched] {
                    matched + 1
                } else {
                    usize::from(b == PASTE_END[0])
                };
                if matched == PASTE_END.len() {
                    let following = &chunk[i + 1..n];
                    if let Some(&key) = following.first() {
                        self.queued.push_front(key);
                    }
                    data.truncate(data.len() - PASTE_END.len() - following.len());
                    break 'paste;
                }
            }
        }
        let mut data = self.paste.take().unwrap();
        if memchr::memchr(b'\r', &data).is_some() {
            let mut after_cr = false;
            data.retain_mut(|b| {
                let keep = !(after_cr && *b == b'\n');
                after_cr = *b == b'\r';
                if after_cr {
                    *b = b'\n';
                }
                keep
            });
        }
        Ok(String::from_utf8(data)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
    }
}
fn multibyte_width(first: u8) -> Option<usize> {
    match first {
        0xc2..=0xdf => Some(2),
        0xe0..=0xef => Some(3),
        0xf0..=0xf4 => Some(4),
        _ => None,
    }
}

pub(super) fn unbound_text(first: u8, session: &Session) -> bool {
    session.bindings.map != Keymap::Command && session.bindings.literal_byte(first)
}

#[cfg(test)]
mod tests {
    use super::Keys;

    #[test]
    fn canceled_paste_stops_at_its_terminator() {
        let mut keys = Keys::new(b"discarded draft\nsecond line\x1b[201~z".to_vec().into());
        keys.discard_end = Some(0);
        keys.discard_paste().unwrap();
        assert_eq!(keys.get().unwrap(), Some(b'z'));
    }
}
