// A provider can abandon slow filesystem I/O when the next key arrives.
// Keep ownership of any unfinished thread until the interpreter can join it.
use std::cell::RefCell;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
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

struct Probe<T> {
    cancelled: AtomicBool,
    done: crate::thread_completion::Completion,
    result: Mutex<Option<T>>,
}

impl Worker {
    pub(crate) fn run<T: Send + 'static>(
        self,
        deadline: Instant,
        waiting: &dyn Fn() -> bool,
        lookup: impl FnOnce(&dyn Fn() -> bool) -> Option<T> + Send + 'static,
    ) -> Option<T> {
        // Let a runnable terminal deliver the next packet before paying for
        // a speculative directory scan. Explicit acceptance supplies its own
        // waiting predicate and must ignore keys after the accepting motion.
        #[cfg(target_os = "linux")]
        if self == Self::Inline {
            std::thread::yield_now();
        }
        if !self.available(deadline, waiting) {
            return None;
        }
        let probe = Arc::new(Probe {
            cancelled: AtomicBool::new(false),
            done: Default::default(),
            result: Mutex::new(None),
        });
        let worker = probe.clone();
        let task = Box::new(move || {
            let _done = worker.done.on_drop();
            let result =
                lookup(&|| worker.cancelled.load(Ordering::Relaxed) || Instant::now() >= deadline);
            *worker.result.lock().unwrap() = result;
        });
        let thread = spawn(task)?;
        if self.finish(thread, deadline, waiting, &probe.done, &probe.cancelled) {
            probe.result.lock().unwrap().take()
        } else {
            None
        }
    }

    fn available(self, deadline: Instant, waiting: &dyn Fn() -> bool) -> bool {
        // Only replace a preceding lookup from this provider after it finishes.
        loop {
            if waiting() || Instant::now() >= deadline {
                return false;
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
                return true;
            }
            super::input::poll_readable(0, 1);
        }
    }

    fn finish(
        self,
        thread: JoinHandle<()>,
        deadline: Instant,
        waiting: &dyn Fn() -> bool,
        done: &crate::thread_completion::Completion,
        cancelled: &AtomicBool,
    ) -> bool {
        while !waiting() && Instant::now() < deadline {
            if done.wait(1, Duration::from_millis(1)) {
                return thread.join().is_ok();
            }
        }
        cancelled.store(true, Ordering::Relaxed);
        CANCELLED.with_borrow_mut(|threads| threads.push((self, thread)));
        false
    }
}

fn spawn(task: Box<dyn FnOnce() + Send>) -> Option<JoinHandle<()>> {
    // Workers must never receive a signal intended for the shell.
    let mut all = unsafe { std::mem::zeroed() };
    unsafe { crate::sys::sigfillset(&mut all) };
    let _mask = crate::traps::SignalMask::block(&all).ok()?;
    std::thread::Builder::new().spawn(task).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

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
