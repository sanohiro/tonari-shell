// A provider can abandon slow filesystem I/O when the next key arrives.
// Keep ownership of any unfinished thread until the interpreter can join it.
use std::cell::RefCell;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Worker {
    Correction,
    Highlight,
    History,
    Inline,
}

thread_local! {
    static CANCELLED: RefCell<Vec<(Worker, JoinHandle<()>)>> = const { RefCell::new(Vec::new()) };
}

/// Before forking an interpreter or replacing its process environment, wait
/// for cancelled filesystem lookups, including those from an edited read.
pub(crate) fn join_workers() {
    CANCELLED.with_borrow_mut(|threads| {
        for (_, thread) in threads.drain(..) {
            let _ = thread.join();
        }
    });
}

impl Worker {
    pub(crate) fn run<T: Send + 'static>(
        self,
        deadline: Instant,
        waiting: &impl Fn() -> bool,
        lookup: impl FnOnce(&dyn Fn() -> bool) -> Option<T> + Send + 'static,
    ) -> Option<T> {
        // Only replace a preceding lookup from this provider after it finishes.
        loop {
            if waiting() || Instant::now() >= deadline {
                return None;
            }
            let ready = CANCELLED.with_borrow_mut(|threads| {
                if let Some(i) = threads.iter().position(|(provider, _)| *provider == self) {
                    if !threads[i].1.is_finished() {
                        return false;
                    }
                    let _ = threads.swap_remove(i).1.join();
                }
                true
            });
            if ready {
                break;
            }
            super::input::poll_readable(0, 1);
        }
        let (send, recv) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        // Workers must never receive a signal intended for the shell.
        let mut all = unsafe { std::mem::zeroed() };
        unsafe { libc::sigfillset(&mut all) };
        let thread = {
            let _mask = crate::traps::SignalMask::block(&all).ok()?;
            std::thread::Builder::new()
                .spawn(move || {
                    let result =
                        lookup(&|| stop.load(Ordering::Relaxed) || Instant::now() >= deadline);
                    let _ = send.send(result);
                })
                .ok()?
        };
        while !waiting() && Instant::now() < deadline {
            match recv.recv_timeout(Duration::from_millis(1)) {
                Ok(result) => {
                    let _ = thread.join();
                    return result;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        cancelled.store(true, Ordering::Relaxed);
        CANCELLED.with_borrow_mut(|threads| threads.push((self, thread)));
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancellation_yields_the_keyboard_and_joins_before_fork() {
        let (started, ready) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let (exited, done) = mpsc::channel();
        let result = Worker::Highlight.run(
            Instant::now() + Duration::from_secs(5),
            &|| ready.try_recv().is_ok(),
            move |_| {
                started.send(()).unwrap();
                wait.recv().unwrap();
                exited.send(()).unwrap();
                Some(true)
            },
        );
        assert_eq!(result, None);
        assert!(done.try_recv().is_err());
        release.send(()).unwrap();
        join_workers();
        done.try_recv().unwrap();
    }
}
