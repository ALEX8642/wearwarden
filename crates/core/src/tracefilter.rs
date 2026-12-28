use std::collections::HashMap;

const PAGING: u32 = 0x2 | 0x40;
/// Bounds memory if a process writes a vast number of files.
const MOST_FILES: usize = 50_000;

/// Drops log entries that are not new data (see docs/spike-results.md).
#[derive(Debug, Default)]
pub struct WriteFilter {
    last: HashMap<usize, (u64, u32, u32)>,
}

impl WriteFilter {
    /// The object is gone, and its address may be used again.
    pub fn closed(&mut self, object: usize) {
        self.last.remove(&object);
    }

    /// Whether this write event on file object `object` should be counted.
    pub fn accept(&mut self, object: usize, offset: u64, size: u32, flags: u32) -> bool {
        if flags & PAGING != 0 {
            return false;
        }
        if self.last.len() >= MOST_FILES && !self.last.contains_key(&object) {
            self.last.clear();
        }
        let before = self.last.insert(object, (offset, size, flags));
        // A fast-path attempt (no flags) reissued as an IRP is one write logged twice.
        !matches!(before, Some((o, s, 0)) if (o, s) == (offset, size) && flags != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn another_file_at_the_same_address_is_not_a_repeat() {
        let mut f = WriteFilter::default();
        assert!(f.accept(1, 0, 100, 0));
        f.closed(1);
        assert!(f.accept(1, 0, 100, 0x60a00));
    }
    #[test]
    fn paging_writes_are_ignored() {
        let mut f = WriteFilter::default();
        assert!(!f.accept(1, 0, 100, 0x2));
        assert!(!f.accept(1, 0, 100, 0x40));
    }
    #[test]
    fn countless_files_do_not_fill_memory() {
        let mut f = WriteFilter::default();
        for n in 0..200_000 {
            f.accept(n, 0, 10, 0);
        }
        assert!(f.last.len() <= MOST_FILES);
    }
}
