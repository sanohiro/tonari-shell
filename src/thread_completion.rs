// A single waiter can observe one or several workers completing. Each worker
// signals on scope exit, including during unwinding in host-toolchain builds.
use std::sync::{Condvar, Mutex};
use std::time::Duration;

#[derive(Default)]
pub(crate) struct Completion {
    finished: Mutex<usize>,
    changed: Condvar,
}

impl Completion {
    pub(crate) fn on_drop(&self) -> Finished<'_> {
        Finished(self)
    }

    pub(crate) fn wait(&self, count: usize, timeout: Duration) -> bool {
        let finished = self.finished.lock().unwrap();
        let (finished, _) = self
            .changed
            .wait_timeout_while(finished, timeout, |n| *n < count)
            .unwrap();
        *finished >= count
    }
}

pub(crate) struct Finished<'a>(&'a Completion);

impl Drop for Finished<'_> {
    fn drop(&mut self) {
        *self.0.finished.lock().unwrap() += 1;
        self.0.changed.notify_one();
    }
}
