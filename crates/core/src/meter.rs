//! Adds up what programs write to files, and how much of it only replaced what was there.
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// How many times its own size a file is written before it counts as rewritten.
const RATIO: u64 = 20;
/// Smaller amounts are not worth looking up the file's length for.
const WORTH_A_LOOK: u64 = 1_000_000;
/// Bounds memory when a program writes a vast number of files.
const MOST_FILES: usize = 20_000;
/// Hours without a write before a file is forgotten.
const FORGET_AFTER: u32 = 24;

/// The path of a program's own file.
pub type Program = Arc<str>;

#[derive(Debug)]
struct File {
    path: String,
    /// Who wrote it last.
    by: Program,
    written: u64,
    /// The largest the file is known to have been.
    size: u64,
    /// The file's length was looked up: a write near the start of a large file says little.
    sized: bool,
    /// Rewritten bytes already handed out.
    counted: u64,
    last: u32,
}

impl File {
    fn excess(&self) -> u64 {
        self.written.saturating_sub(self.size)
    }

    fn is_rewritten(&self) -> bool {
        self.excess() >= WORTH_A_LOOK && self.written > self.size.saturating_mul(RATIO)
    }
}

/// Bytes a program wrote to a file beyond the file's size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rewritten {
    pub path: String,
    pub size: u64,
    pub bytes: u64,
}

/// One program since the last time this was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drained {
    pub program: Program,
    pub written: u64,
    pub rewritten: Vec<Rewritten>,
}

#[derive(Debug, Default)]
struct New {
    written: u64,
    /// By key of the file.
    rewritten: HashMap<String, u64>,
}

#[derive(Debug, Default)]
pub struct Meter {
    files: HashMap<String, File>,
    new: HashMap<Program, New>,
    unsized_files: HashSet<String>,
}

/// Windows file names differ only in more than case.
fn key(path: &str) -> String {
    path.to_lowercase()
}

impl Meter {
    /// `end` is where in the file the write ended. `hour` only has to grow.
    pub fn write(&mut self, program: &Program, path: &str, bytes: u64, end: u64, hour: u32) {
        let key = key(path);
        if self.files.len() >= MOST_FILES && !self.files.contains_key(&key) {
            self.make_room();
        }
        let file = self.files.entry(key.clone()).or_insert_with(|| File {
            path: path.to_string(),
            by: program.clone(),
            written: 0,
            size: 0,
            sized: false,
            counted: 0,
            last: hour,
        });
        file.written = file.written.saturating_add(bytes);
        file.size = file.size.max(end);
        file.last = hour;
        if file.by != *program {
            file.by = program.clone();
        }
        let new = match self.new.get_mut(program) {
            Some(new) => new,
            None => self.new.entry(program.clone()).or_default(),
        };
        new.written = new.written.saturating_add(bytes);
        self.count(key);
    }

    /// Hand out what the file's last writer rewrote, if that is certain.
    fn count(&mut self, key: String) {
        let Some(file) = self.files.get_mut(&key).filter(|f| f.is_rewritten()) else {
            return;
        };
        if !file.sized {
            self.unsized_files.insert(key);
            return;
        }
        let more = file.excess().saturating_sub(file.counted);
        if more > 0 {
            file.counted += more;
            let new = self.new.entry(file.by.clone()).or_default();
            *new.rewritten.entry(key).or_default() += more;
        }
    }

    /// What was written under the old name counts for the new one: programs often write a temporary
    /// file and put it in place of the real one.
    pub fn rename(&mut self, from: &str, to: &str) {
        let (from, to_key) = (key(from), key(to));
        if from == to_key {
            return;
        }
        let Some(mut moved) = self.files.remove(&from) else {
            return;
        };
        self.unsized_files.remove(&from);
        if let Some(old) = self.files.remove(&to_key) {
            moved.written = moved.written.saturating_add(old.written);
            moved.size = moved.size.max(old.size);
            moved.counted = moved.counted.saturating_add(old.counted);
            moved.sized = old.sized;
        }
        moved.path = to.to_string();
        // Rewritten bytes not handed out yet move too, or they would have no file.
        for new in self.new.values_mut() {
            if let Some(bytes) = new.rewritten.remove(&from) {
                *new.rewritten.entry(to_key.clone()).or_default() += bytes;
            }
        }
        self.files.insert(to_key.clone(), moved);
        self.count(to_key);
    }

    /// Files that look rewritten but whose real length is needed to be sure.
    pub fn unsized_files(&self) -> Vec<String> {
        self.unsized_files
            .iter()
            .filter_map(|key| self.files.get(key))
            .map(|f| f.path.clone())
            .collect()
    }

    /// The length of a file from `unsized_files`, or 0 if it is gone.
    pub fn sized(&mut self, path: &str, length: u64) {
        let key = key(path);
        self.unsized_files.remove(&key);
        if let Some(file) = self.files.get_mut(&key) {
            file.size = file.size.max(length);
            file.sized = true;
            self.count(key);
        }
    }

    /// Everything since the last call, and forget files no longer written.
    pub fn drain(&mut self, hour: u32) -> Vec<Drained> {
        let new = std::mem::take(&mut self.new);
        let drained = new
            .into_iter()
            .map(|(program, new)| Drained {
                program,
                written: new.written,
                rewritten: new
                    .rewritten
                    .into_iter()
                    .filter_map(|(key, bytes)| {
                        let file = self.files.get(&key)?;
                        Some(Rewritten {
                            path: file.path.clone(),
                            size: file.size.max(1),
                            bytes,
                        })
                    })
                    .collect(),
            })
            .collect();
        self.files
            .retain(|_, f| hour.saturating_sub(f.last) < FORGET_AFTER);
        let files = &self.files;
        self.unsized_files.retain(|key| files.contains_key(key));
        drained
    }

    /// Forget at least half the files, those least rewritten first, so this runs rarely.
    fn make_room(&mut self) {
        let waiting: HashSet<String> = self
            .new
            .values()
            .flat_map(|n| n.rewritten.keys().cloned())
            .collect();
        let mut all: Vec<u64> = self.files.values().map(File::excess).collect();
        let middle = all.len() / 2;
        let least = *all.select_nth_unstable(middle).1;
        let more = self.files.values().filter(|f| f.excess() > least).count();
        // Of those that tie, some stay.
        let mut ties = if least > 0 { middle.saturating_sub(more) } else { 0 };
        self.files.retain(|key, f| {
            let tie = f.excess() == least && ties > 0;
            ties -= usize::from(tie);
            tie || f.excess() > least || waiting.contains(key)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1_000_000;

    fn program(name: &str) -> Program {
        name.into()
    }
    fn total(drained: &[Drained], name: &str) -> (u64, u64) {
        drained
            .iter()
            .filter(|d| &*d.program == name)
            .fold((0, 0), |sum, d| {
                let rewritten: u64 = d.rewritten.iter().map(|r| r.bytes).sum();
                (sum.0 + d.written, sum.1 + rewritten)
            })
    }
    /// Look up lengths as the service does, all the same.
    fn size_all(m: &mut Meter, length: u64) {
        for path in m.unsized_files() {
            m.sized(&path, length);
        }
    }

    #[test]
    fn rewriting_counts_from_the_first_byte_once_it_is_certain() {
        let (mut m, a) = (Meter::default(), program("a"));
        for _ in 0..50 {
            m.write(&a, r"C:\x.db", MB, MB, 1);
        }
        assert_eq!(
            total(&m.drain(1), "a"),
            (50 * MB, 0),
            "its length is not known yet"
        );
        size_all(&mut m, MB);
        let drained = m.drain(1);
        assert_eq!(total(&drained, "a"), (0, 49 * MB));
        assert_eq!(drained[0].rewritten[0].size, MB);
        m.write(&a, r"C:\x.db", MB, MB, 2);
        assert_eq!(total(&m.drain(2), "a"), (MB, MB));
        assert!(m.drain(2).is_empty());
    }
    #[test]
    fn writing_the_start_of_a_large_file_is_not_rewriting_it() {
        let (mut m, a) = (Meter::default(), program("a"));
        for _ in 0..3 {
            for _ in 0..100 {
                m.write(&a, r"C:\big.db", MB, MB, 1);
            }
            size_all(&mut m, 900 * MB);
        }
        assert_eq!(total(&m.drain(1), "a"), (300 * MB, 0));
    }
    #[test]
    fn a_download_is_not_rewriting() {
        let (mut m, a) = (Meter::default(), program("a"));
        for n in 1..=1000 {
            m.write(&a, r"C:\game.pak", 10 * MB, n * 10 * MB, 1);
        }
        assert!(m.unsized_files().is_empty());
        assert_eq!(total(&m.drain(1), "a"), (10_000 * MB, 0));
    }
    #[test]
    fn a_temporary_file_with_a_new_name_each_time_counts_for_the_file_it_replaces() {
        let (mut m, a) = (Meter::default(), program("a"));
        for n in 0..60 {
            let temp = format!(r"C:\{n}.tmp");
            m.write(&a, &temp, MB, MB, 1);
            m.rename(&temp, r"C:\a.json");
            size_all(&mut m, MB);
        }
        let drained = m.drain(1);
        assert_eq!(total(&drained, "a"), (60 * MB, 59 * MB));
        assert_eq!(drained[0].rewritten[0].path, r"C:\a.json");
    }
    #[test]
    fn the_case_of_a_path_does_not_matter() {
        let (mut m, a) = (Meter::default(), program("a"));
        for n in 0..30 {
            let path = if n % 2 == 0 {
                r"C:\System32\x"
            } else {
                r"C:\system32\X"
            };
            m.write(&a, path, MB, MB, 1);
        }
        assert_eq!(m.unsized_files(), [r"C:\System32\x"]);
        m.rename(r"C:\System32\x", r"C:\system32\X");
        assert_eq!(m.unsized_files().len(), 1, "a change of case is not another file");
    }
    #[test]
    fn each_program_answers_for_its_own_writes() {
        let (mut m, a, b) = (Meter::default(), program("a"), program("b"));
        for _ in 0..30 {
            m.write(&a, r"C:\x", MB, MB, 1);
        }
        size_all(&mut m, MB);
        for _ in 0..5 {
            m.write(&b, r"C:\x", MB, MB, 1);
        }
        let drained = m.drain(1);
        assert_eq!(total(&drained, "a"), (30 * MB, 29 * MB));
        assert_eq!(total(&drained, "b"), (5 * MB, 5 * MB));
    }
    #[test]
    fn files_not_written_for_a_day_are_forgotten() {
        let (mut m, a) = (Meter::default(), program("a"));
        for _ in 0..30 {
            m.write(&a, r"C:\x", MB, MB, 1);
        }
        m.drain(24);
        assert_eq!((m.files.len(), m.unsized_files().len()), (1, 1));
        m.drain(25);
        assert_eq!((m.files.len(), m.unsized_files().len()), (0, 0));
    }
    #[test]
    fn an_hour_that_goes_backwards_forgets_nothing() {
        let (mut m, a) = (Meter::default(), program("a"));
        m.write(&a, r"C:\x", MB, MB, 100);
        m.drain(5);
        assert_eq!(m.files.len(), 1);
    }
    #[test]
    fn countless_files_do_not_fill_memory_or_hide_the_worst() {
        let (mut m, a) = (Meter::default(), program("a"));
        for n in 0..200_000u64 {
            m.write(&a, &format!(r"C:\once-{n}"), 10, 10, 1);
            m.write(&a, &format!(r"C:\twice-{}", n / 3), 10, 10, 1);
            if n % 1000 == 0 {
                m.write(&a, r"C:\worst", MB, 10, 1);
                size_all(&mut m, 0);
            }
            assert!(m.files.len() <= MOST_FILES);
        }
        let (_, rewritten) = total(&m.drain(1), "a");
        assert_eq!(rewritten, 200 * MB - 10);
    }
    #[test]
    fn equally_rewritten_files_are_not_all_forgotten() {
        let (mut m, a) = (Meter::default(), program("a"));
        for n in 0..=MOST_FILES {
            m.write(&a, &format!("C:\\same-{n}"), 100 * MB, 10, 1);
        }
        assert!((MOST_FILES / 4..=MOST_FILES / 2 + 1).contains(&m.files.len()));
    }
}
