use std::collections::HashMap;

/// One program, identified without its install folder so updates keep their history.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct AppKey {
    pub publisher: Option<String>,
    /// Lowercase executable file name.
    pub program: String,
}

#[derive(Debug, Clone)]
pub struct ProcSample {
    pub pid: u32,
    /// Process start time, which tells a reused process ID apart.
    pub started: u64,
    pub app: AppKey,
    /// Total bytes this process has written since it started.
    pub written: u64,
}

#[derive(Debug, Default)]
pub struct Accumulator {
    seen: HashMap<(u32, u64), u64>,
}

impl Accumulator {
    /// New bytes per app since the previous call. Processes that have gone are forgotten.
    pub fn add(&mut self, samples: &[ProcSample]) -> HashMap<AppKey, u64> {
        let mut new = HashMap::new();
        let mut seen = HashMap::with_capacity(samples.len());
        for s in samples {
            let key = (s.pid, s.started);
            let before = self.seen.get(&key).copied().unwrap_or(0);
            *new.entry(s.app.clone()).or_insert(0) += s.written.saturating_sub(before);
            seen.insert(key, s.written);
        }
        self.seen = seen;
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1_000_000_000;
    fn app() -> AppKey {
        AppKey {
            publisher: Some("Acme".into()),
            program: "a.exe".into(),
        }
    }
    fn p(pid: u32, started: u64, written: u64) -> ProcSample {
        ProcSample {
            pid,
            started,
            app: app(),
            written,
        }
    }

    #[test]
    fn first_sight_counts_what_the_process_has_written() {
        let mut a = Accumulator::default();
        assert_eq!(a.add(&[p(1, 1, GB)])[&app()], GB);
    }
    #[test]
    fn only_new_bytes_count_on_later_samples() {
        let mut a = Accumulator::default();
        a.add(&[p(1, 1, GB)]);
        assert_eq!(a.add(&[p(1, 1, 3 * GB)])[&app()], 2 * GB);
    }
    #[test]
    fn reused_pid_is_a_new_process() {
        let mut a = Accumulator::default();
        a.add(&[p(7, 100, 5 * GB)]);
        assert_eq!(a.add(&[p(7, 200, GB)])[&app()], GB);
    }
    #[test]
    fn counter_going_backwards_never_underflows() {
        let mut a = Accumulator::default();
        a.add(&[p(7, 100, 5 * GB)]);
        assert_eq!(a.add(&[p(7, 100, GB)]).get(&app()).copied().unwrap_or(0), 0);
    }
    #[test]
    fn processes_of_one_app_are_summed() {
        let mut a = Accumulator::default();
        assert_eq!(a.add(&[p(1, 1, GB), p(2, 2, GB)])[&app()], 2 * GB);
    }
}
