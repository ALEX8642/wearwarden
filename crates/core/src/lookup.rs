//! Runs a system call that may never return, without waiting for it.
use std::{
    sync::mpsc::{self, Receiver},
    thread,
    time::Duration,
};

/// One piece of work at a time. If it hangs, only its own thread is lost.
#[derive(Debug)]
pub struct Lookup<T>(Option<Receiver<T>>);

impl<T> Default for Lookup<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: Send + 'static> Lookup<T> {
    pub fn busy(&self) -> bool {
        self.0.is_some()
    }

    /// Does nothing while earlier work is unfinished.
    pub fn start(&mut self, work: impl FnOnce() -> T + Send + 'static) {
        if self.busy() {
            return;
        }
        let (done, result) = mpsc::channel();
        self.0 = Some(result);
        thread::spawn(move || done.send(work()));
    }

    /// The result, once, if it arrives within `wait`.
    pub fn take(&mut self, wait: Duration) -> Option<T> {
        let result = self.0.as_ref()?.recv_timeout(wait);
        // Work that panicked is over too.
        if !matches!(result, Err(mpsc::RecvTimeoutError::Timeout)) {
            self.0 = None;
        }
        result.ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const LONG: Duration = Duration::from_secs(10);

    #[test]
    fn a_result_is_given_once_and_the_next_can_start() {
        let mut l = Lookup::default();
        l.start(|| 1);
        assert_eq!(l.take(LONG), Some(1));
        assert_eq!(l.take(LONG), None);
        l.start(|| 2);
        assert_eq!(l.take(LONG), Some(2));
    }
    #[test]
    fn hung_work_holds_nobody_up_and_is_not_piled_on() {
        let mut l = Lookup::default();
        let started = Instant::now();
        l.start(|| {
            thread::sleep(LONG);
            1
        });
        l.start(|| panic!("a second one must not start"));
        assert_eq!(l.take(Duration::from_millis(10)), None);
        assert!(l.busy() && started.elapsed() < Duration::from_secs(5));
    }
    #[test]
    fn work_that_panics_does_not_block_the_next() {
        let mut l = Lookup::default();
        l.start(|| -> u8 { panic!("expected in this test") });
        assert_eq!(l.take(LONG), None);
        assert!(!l.busy());
    }
}
