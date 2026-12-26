use crate::rewrite::FileEvent;
use std::collections::HashMap;

const PAGING: u32 = 0x2 | 0x40;

/// Drops log entries that are not new data (see docs/spike-results.md).
#[derive(Debug, Default)]
pub struct WriteFilter {
    last: HashMap<usize, (u64, u32, u32)>,
}

impl WriteFilter {
    /// Whether this write event on file object `object` should be counted.
    pub fn accept(&mut self, object: usize, offset: u64, size: u32, flags: u32) -> bool {
        if flags & PAGING != 0 {
            return false;
        }
        let before = self.last.insert(object, (offset, size, flags));
        // A fast-path attempt (no flags) reissued as an IRP is one write logged twice.
        !matches!(before, Some((o, s, 0)) if (o, s) == (offset, size) && flags != 0)
    }
}

/// Writes summed per file, so a long trace stays small in memory.
#[derive(Debug, Default)]
pub struct Totals(HashMap<String, (u64, u64)>);

impl Totals {
    pub fn write(&mut self, path: &str, bytes: u64, end_offset: u64) {
        let f = match self.0.get_mut(path) {
            Some(f) => f,
            None => self.0.entry(path.to_string()).or_default(),
        };
        f.0 = f.0.saturating_add(bytes);
        f.1 = f.1.max(end_offset);
    }

    pub fn rename(&mut self, from: &str, to: &str) {
        if let Some((bytes, end)) = self.0.remove(from) {
            self.write(to, bytes, end);
        }
    }

    pub fn into_events(self) -> Vec<FileEvent> {
        self.0
            .into_iter()
            .map(|(path, (bytes, end_offset))| FileEvent::Write {
                path,
                bytes,
                end_offset,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rewrite::{find_rewrites, FileEvent};

    #[test]
    fn a_reissued_fast_write_counts_once() {
        let mut f = WriteFilter::default();
        assert!(f.accept(1, 0, 100, 0));
        assert!(!f.accept(1, 0, 100, 0x60a00));
    }
    #[test]
    fn a_real_second_write_at_the_same_place_counts() {
        let mut f = WriteFilter::default();
        assert!(f.accept(1, 0, 100, 0x60a00));
        assert!(f.accept(1, 0, 100, 0x60a00));
    }
    #[test]
    fn paging_writes_are_ignored() {
        let mut f = WriteFilter::default();
        assert!(!f.accept(1, 0, 100, 0x2));
        assert!(!f.accept(1, 0, 100, 0x40));
    }
    #[test]
    fn rename_folds_the_temp_file_into_the_target() {
        let mut t = Totals::default();
        for _ in 0..30 {
            t.write("a.tmp", 20_000_000, 20_000_000);
            t.rename("a.tmp", "a.json");
        }
        let events = t.into_events();
        assert_eq!(events.len(), 1);
        assert!(matches!(&events[0], FileEvent::Write { path, bytes: 600_000_000, .. } if path == "a.json"));
        assert_eq!(find_rewrites(&events)[0].size, 20_000_000);
    }
}
