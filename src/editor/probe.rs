// Run at most one speculative filesystem lookup per provider. The editor owns
// the terminal and may abandon a blocked remote filesystem as soon as a key arrives.
use std::cell::RefCell;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct Worker(RefCell<Option<(libc::pid_t, JoinHandle<()>)>>);

impl Worker {
    pub(crate) fn run<T: Send + 'static>(
        &self,
        deadline: Instant,
        waiting: &impl Fn() -> bool,
        lookup: impl FnOnce(&dyn Fn() -> bool) -> Option<T> + Send + 'static,
    ) -> Option<T> {
        let mut slot = self.0.borrow_mut();
        let pid = unsafe { libc::getpid() };
        // A cancelled scan may be finishing the preceding keystroke. Allow its
        // replacement to run while the new draft remains idle.
        while slot
            .as_ref()
            .is_some_and(|(owner, task)| *owner == pid && !task.is_finished())
        {
            if waiting() || Instant::now() >= deadline {
                return None;
            }
            super::input::poll_readable(0, 1);
        }
        let (send, recv) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        // Workers must never receive a signal intended for the shell.
        let mut all = unsafe { std::mem::zeroed() };
        unsafe { libc::sigfillset(&mut all) };
        {
            let _mask = crate::traps::SignalMask::block(&all).ok()?;
            *slot = Some((
                pid,
                std::thread::Builder::new()
                    .spawn(move || {
                        let result =
                            lookup(&|| stop.load(Ordering::Relaxed) || Instant::now() >= deadline);
                        let _ = send.send(result);
                    })
                    .ok()?,
            ));
        }
        while !waiting() && Instant::now() < deadline {
            match recv.recv_timeout(Duration::from_millis(1)) {
                Ok(result) => {
                    // The lookup is done even if its thread is still exiting.
                    slot.take();
                    return result;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        cancelled.store(true, Ordering::Relaxed);
        None
    }
}
