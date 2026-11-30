// A speculative lookup can block on a remote filesystem. Only the editor
// may paint or consume input. A late lookup owns its data and its reply expires.
use std::time::{Duration, Instant};

pub(crate) fn run<T: Send + 'static>(
    deadline: Instant,
    waiting: &impl Fn() -> bool,
    probe: impl FnOnce() -> Option<T> + Send + 'static,
) -> Option<T> {
    use std::cell::RefCell;
    use std::sync::mpsc;
    thread_local! {
        static WORKER: RefCell<Option<(libc::pid_t, std::thread::JoinHandle<()>)>> = const { RefCell::new(None) };
    }
    let (send, recv) = mpsc::channel();
    WORKER.with_borrow_mut(|slot| {
        let pid = unsafe { libc::getpid() };
        if slot
            .as_ref()
            .is_some_and(|(owner, w)| *owner == pid && !w.is_finished())
        {
            return None;
        }
        // The editor thread handles shell signals, including trapped signals.
        let mut all = unsafe { std::mem::zeroed() };
        unsafe { libc::sigfillset(&mut all) };
        let _mask = crate::traps::SignalMask::block(&all).ok()?;
        *slot = Some((
            pid,
            std::thread::Builder::new()
                .spawn(move || {
                    let _ = send.send(probe());
                })
                .ok()?,
        ));
        Some(())
    })?;
    while !waiting() && Instant::now() < deadline {
        match recv.recv_timeout(Duration::from_millis(1)) {
            Ok(result) => return result,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    None
}
