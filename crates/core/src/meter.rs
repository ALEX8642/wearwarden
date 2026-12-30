//! Adds up what programs write to files, and how much of it only replaced what was there.
use crate::places::Places;
use std::{collections::HashMap, mem, sync::Arc};

/// A file counts as rewritten once this many times its size was written to it.
const RATIO: u64 = 20;
/// Programs and files below this are not worth reporting.
const WORTH_A_LOOK: u64 = 1_000_000;
// These bound memory whatever programs do.
const MOST_FILES: usize = 20_000;
const MOST_PROGRAMS: usize = 2_000;
const OTHERS: &str = "(other programs)";
const MOST_PARTS: usize = 100;
const MOST_PARTS_IN_ALL: usize = 200_000;
const MOST_RENAMES: usize = 1_000;

/// The path of a program's own file.
pub type Program = Arc<str>;

/// What one program wrote to a file in one hour.
#[derive(Debug)]
struct Part {
    hour: u32,
    program: Program,
    bytes: u64,
    /// The furthest into the file it wrote.
    end: u64,
    /// Bytes already handed out as rewritten.
    counted: u64,
    /// Bytes already added to the program's folders.
    placed: u64,
}

#[derive(Debug)]
struct File {
    path: String,
    parts: Vec<Part>,
}

impl File {
    fn written(&self) -> u64 {
        self.parts.iter().fold(0, |sum, p| sum.saturating_add(p.bytes))
    }

    /// How much of the file was written at all. More bytes than this must have gone over old ones,
    /// however long the file itself is.
    fn size(&self) -> u64 {
        self.parts.iter().map(|p| p.end).max().unwrap_or(0)
    }

    fn is_rewritten(&self) -> bool {
        let written = self.written();
        written >= WORTH_A_LOOK && written > self.size().saturating_mul(RATIO)
    }

    fn add(&mut self, part: Part) {
        let same = |p: &&mut Part| p.hour == part.hour && p.program == part.program;
        if let Some(p) = self.parts.iter_mut().rev().find(same) {
            p.bytes = p.bytes.saturating_add(part.bytes);
            p.end = p.end.max(part.end);
            p.counted = p.counted.saturating_add(part.counted);
            p.placed = p.placed.saturating_add(part.placed);
            return;
        }
        if self.parts.len() >= MOST_PARTS {
            self.parts.remove(0);
        }
        self.parts.push(part);
    }

    /// Add what was written since the last time to the folders of the programs that did.
    fn place(&mut self, places: &mut HashMap<Program, Places>) {
        for at in 0..self.parts.len() {
            let new = self.parts[at].bytes - self.parts[at].placed;
            if new == 0 {
                continue;
            }
            self.parts[at].placed = self.parts[at].bytes;
            let mut program = self.parts[at].program.clone();
            if places.len() >= MOST_PROGRAMS && !places.contains_key(&program) {
                program = OTHERS.into();
            }
            places.entry(program).or_default().add(&self.path, new);
        }
    }
}

/// Bytes a program wrote in one hour to a file that was written many times over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rewritten {
    pub path: String,
    pub size: u64,
    pub bytes: u64,
    pub hour: u32,
}

/// One program since the last time this was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drained {
    pub program: Program,
    pub written: u64,
    pub rewritten: Vec<Rewritten>,
    /// Where it went, as far as the files are known.
    pub places: Places,
}

#[derive(Debug, Default)]
pub struct Meter {
    files: HashMap<String, File>,
    /// Bytes per program not handed out yet.
    written: HashMap<Program, u64>,
    /// The folders those went to.
    places: HashMap<Program, Places>,
    /// Where files went that were renamed since the last drain.
    renamed: HashMap<String, String>,
}

/// Windows file names differ only in more than case.
fn key(path: &str) -> String {
    path.to_lowercase()
}

impl Meter {
    /// Count bytes for a program only, when the file is not known.
    pub fn wrote(&mut self, program: &Program, bytes: u64) {
        if let Some(sum) = self.written.get_mut(program) {
            *sum = sum.saturating_add(bytes);
            return;
        }
        if self.written.len() >= MOST_PROGRAMS {
            self.written.retain(|_, bytes| *bytes >= WORTH_A_LOOK);
        }
        if self.written.len() >= MOST_PROGRAMS {
            *self.written.entry(OTHERS.into()).or_default() += bytes;
        } else {
            self.written.insert(program.clone(), bytes);
        }
    }

    /// `end` is where in the file the write ended, or `None` if it was added to the end.
    pub fn write(&mut self, program: &Program, path: &str, bytes: u64, end: Option<u64>, hour: u32) {
        self.wrote(program, bytes);
        let key = key(path);
        if self.files.len() >= MOST_FILES && !self.files.contains_key(&key) {
            self.make_room();
        }
        let file = self.files.entry(key).or_insert_with(|| File {
            path: path.to_string(),
            parts: Vec::new(),
        });
        let end = end.unwrap_or_else(|| file.size().saturating_add(bytes));
        file.add(Part {
            hour,
            program: program.clone(),
            bytes,
            end,
            counted: 0,
            placed: 0,
        });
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
        // Windows' ReplaceFile first moves the old file out of the way, under a name of its own.
        let away = self.renamed.remove(&to_key);
        let replaced = self.files.remove(&to_key).or_else(|| self.files.remove(&away?));
        for part in replaced.into_iter().flat_map(|f| f.parts) {
            moved.add(part);
        }
        moved.path = to.to_string();
        self.files.insert(to_key.clone(), moved);
        if self.renamed.len() < MOST_RENAMES {
            self.renamed.insert(from, to_key);
        }
    }

    /// Everything since the last call. What was written before the hour `since` is forgotten.
    pub fn drain(&mut self, since: u32) -> Vec<Drained> {
        self.renamed.clear();
        let mut rewritten: HashMap<Program, Vec<Rewritten>> = HashMap::new();
        let mut placed = mem::take(&mut self.places);
        self.files.retain(|_, file| {
            file.place(&mut placed);
            file.parts.retain(|p| p.hour >= since);
            if file.is_rewritten() {
                let size = file.size().max(1);
                for p in file.parts.iter_mut().filter(|p| p.bytes > p.counted) {
                    rewritten.entry(p.program.clone()).or_default().push(Rewritten {
                        path: file.path.clone(),
                        size,
                        bytes: p.bytes - p.counted,
                        hour: p.hour,
                    });
                    p.counted = p.bytes;
                }
            }
            !file.parts.is_empty()
        });
        let parts = |files: &HashMap<String, File>| files.values().map(|f| f.parts.len()).sum::<usize>();
        while parts(&self.files) > MOST_PARTS_IN_ALL {
            self.make_room();
        }
        let mut drained = Vec::new();
        for (program, written) in mem::take(&mut self.written) {
            let rewritten = rewritten.remove(&program).unwrap_or_default();
            if written < WORTH_A_LOOK && rewritten.is_empty() {
                // Most programs write next to nothing: wait until it adds up.
                self.written.insert(program, written);
                continue;
            }
            drained.push(Drained {
                places: placed.remove(&program).unwrap_or_default(),
                program,
                written,
                rewritten,
            });
        }
        drained.extend(rewritten.into_iter().map(|(program, rewritten)| Drained {
            program,
            written: 0,
            rewritten,
            places: Places::default(),
        }));
        placed.retain(|program, _| self.written.contains_key(program));
        self.places = placed;
        drained
    }

    /// Forget at least half the files, those least rewritten first, so this runs rarely.
    fn make_room(&mut self) {
        for file in self.files.values_mut() {
            file.place(&mut self.places);
        }
        let excess = |f: &File| f.written().saturating_sub(f.size());
        let mut all: Vec<u64> = self.files.values().map(excess).collect();
        let middle = all.len() / 2;
        let least = *all.select_nth_unstable(middle).1;
        let more = self.files.values().filter(|f| excess(f) > least).count();
        // Of those that tie, some stay.
        let mut ties = if least > 0 { middle.saturating_sub(more) } else { 0 };
        self.files.retain(|_, f| {
            let tie = excess(f) == least && ties > 0;
            ties -= usize::from(tie);
            tie || excess(f) > least
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1_000_000;
    const X: &str = r"C:\x.db";

    fn program(name: &str) -> Program {
        name.into()
    }
    /// Bytes written and rewritten.
    fn total(drained: &[Drained], name: &str) -> (u64, u64) {
        drained
            .iter()
            .filter(|d| &*d.program == name)
            .fold((0, 0), |sum, d| {
                let rewritten: u64 = d.rewritten.iter().map(|r| r.bytes).sum();
                (sum.0 + d.written, sum.1 + rewritten)
            })
    }
    /// Write the first MB of the file this many times.
    fn again(m: &mut Meter, a: &Program, path: &str, times: u32, hour: u32) {
        for _ in 0..times {
            m.write(a, path, MB, Some(MB), hour);
        }
    }

    #[test]
    fn a_file_counts_once_written_over_twenty_times_and_then_from_the_first_byte() {
        let (mut m, a) = (Meter::default(), program("a"));
        again(&mut m, &a, X, 20, 1);
        assert_eq!(total(&m.drain(0), "a"), (20 * MB, 0));
        again(&mut m, &a, X, 1, 2);
        let drained = m.drain(0);
        assert_eq!(total(&drained, "a"), (MB, 21 * MB));
        let hours: Vec<_> = drained[0]
            .rewritten
            .iter()
            .map(|r| (r.hour, r.bytes, r.size))
            .collect();
        assert_eq!(hours, [(1, 20 * MB, MB), (2, MB, MB)], "each hour has its own");
        again(&mut m, &a, X, 2, 2);
        assert_eq!(total(&m.drain(0), "a"), (2 * MB, 2 * MB));
        assert!(m.drain(0).is_empty());
    }
    #[test]
    fn every_byte_is_placed_once_even_when_files_are_forgotten_or_renamed() {
        let (mut m, a) = (Meter::default(), program("a"));
        let mut places = Places::default();
        for n in 0..50_000u32 {
            m.write(&a, &format!(r"C:\Temp\{n}"), MB, Some(MB), n / 1_000);
            m.write(&a, r"C:\new.tmp", MB, Some(MB), 1);
            m.rename(r"C:\new.tmp", r"C:\a.json");
            if n % 7_000 == 0 {
                m.drain(0).into_iter().for_each(|d| places.absorb(d.places));
            }
        }
        m.drain(0).into_iter().for_each(|d| places.absorb(d.places));
        let top: Vec<_> = places.top(3).into_iter().map(|p| (p.folder, p.written)).collect();
        assert_eq!(
            top,
            [(r"C:\".into(), 50_000 * MB), (r"C:\Temp\".into(), 50_000 * MB)]
        );
        assert!(m.places.is_empty());
    }
    #[test]
    fn countless_programs_do_not_fill_memory() {
        let mut m = Meter::default();
        for n in 0..60_000 {
            m.write(&program(&format!("{n}")), &format!(r"C:\{n}"), MB, Some(MB), 1);
            assert!(m.places.len() <= MOST_PROGRAMS + 1);
        }
        assert!(m.drain(0).len() <= MOST_PROGRAMS + 1);
    }
    #[test]
    fn small_amounts_are_not_rewriting() {
        let (mut m, a) = (Meter::default(), program("a"));
        for _ in 0..999 {
            m.write(&a, X, 1_000, Some(1_000), 1);
        }
        assert!(m.drain(0).is_empty(), "nor is the program worth a look yet");
        m.write(&a, X, 1_000, Some(1_000), 1);
        assert_eq!(total(&m.drain(0), "a"), (MB, MB));
    }
    #[test]
    fn a_download_or_random_writes_in_a_large_file_are_not_rewriting() {
        let (mut m, a) = (Meter::default(), program("a"));
        for n in 1..=1000 {
            m.write(&a, r"C:\game.pak", 10 * MB, Some(n * 10 * MB), 1);
            m.write(&a, r"C:\big.db", MB, Some((n * 7919 % 900) * MB), 1);
        }
        assert_eq!(total(&m.drain(0), "a"), (11_000 * MB, 0));
    }
    #[test]
    fn adding_to_the_end_is_not_rewriting() {
        let (mut m, a) = (Meter::default(), program("a"));
        for hour in 0..100 {
            for _ in 0..100 {
                m.write(&a, r"C:\a.log", MB, None, hour);
            }
            assert_eq!(total(&m.drain(hour.saturating_sub(23)), "a"), (100 * MB, 0));
        }
    }
    #[test]
    fn only_the_last_day_of_use_counts() {
        // 7 times its size a day is not much, however long the PC stays on.
        let (mut m, a) = (Meter::default(), program("a"));
        for hour in 0..200u32 {
            m.write(&a, X, 60 * MB, Some(200 * MB), hour);
            let drained = m.drain(hour.saturating_sub(23));
            assert_eq!(total(&drained, "a"), (60 * MB, 0), "{hour}");
        }
        assert_eq!(m.files[&key(X)].parts.len(), 24);
    }
    #[test]
    fn a_file_that_was_once_long_is_judged_by_what_is_written_now() {
        let (mut m, a) = (Meter::default(), program("a"));
        m.write(&a, r"C:\x.db-wal", 1000 * MB, Some(1000 * MB), 0);
        again(&mut m, &a, r"C:\x.db-wal", 400, 1);
        assert_eq!(total(&m.drain(0), "a").1, 0);
        assert_eq!(total(&m.drain(1), "a").1, 400 * MB);
    }
    #[test]
    fn a_temporary_file_with_a_new_name_each_time_counts_for_the_file_it_replaces() {
        let (mut m, a) = (Meter::default(), program("a"));
        for n in 0..60 {
            let temp = format!(r"C:\{n}.tmp");
            again(&mut m, &a, &temp, 1, 1);
            m.rename(&temp, r"C:\a.json");
        }
        let drained = m.drain(0);
        assert_eq!(total(&drained, "a"), (60 * MB, 60 * MB));
        assert_eq!(drained[0].rewritten[0].path, r"C:\a.json");
        assert_eq!(m.files.len(), 1);
    }
    #[test]
    fn a_file_moved_out_of_the_way_first_keeps_its_count() {
        let (mut m, a) = (Meter::default(), program("a"));
        for n in 0..60 {
            again(&mut m, &a, r"C:\new.tmp", 1, 1);
            m.rename(r"C:\a.json", &format!(r"C:\a.json~RF{n}.TMP"));
            m.rename(r"C:\new.tmp", r"C:\a.json");
        }
        let drained = m.drain(0);
        assert_eq!(total(&drained, "a"), (60 * MB, 60 * MB));
        assert_eq!(drained[0].rewritten[0].path, r"C:\a.json");
    }
    #[test]
    fn replacing_a_file_does_not_count_it_twice() {
        let (mut m, a) = (Meter::default(), program("a"));
        let mut sum = 0;
        for _ in 0..60 {
            again(&mut m, &a, r"C:\new.tmp", 1, 1);
            m.rename(r"C:\new.tmp", r"C:\a.json");
            sum += total(&m.drain(0), "a").1;
        }
        assert_eq!(sum, 60 * MB);
    }
    #[test]
    fn a_rename_brings_along_the_size_of_both() {
        let (mut m, a) = (Meter::default(), program("a"));
        m.write(&a, r"C:\long", 100 * MB, Some(100 * MB), 1);
        again(&mut m, &a, r"C:\short", 30, 1);
        m.rename(r"C:\short", r"C:\long");
        assert_eq!(total(&m.drain(0), "a"), (130 * MB, 0));
    }
    #[test]
    fn the_case_of_a_path_does_not_matter() {
        let (mut m, a) = (Meter::default(), program("a"));
        again(&mut m, &a, r"C:\System32\x", 15, 1);
        again(&mut m, &a, r"C:\system32\X", 15, 1);
        m.rename(r"C:\System32\x", r"C:\system32\X");
        assert_eq!(total(&m.drain(0), "a").1, 30 * MB);
    }
    #[test]
    fn each_program_answers_for_its_own_writes() {
        let (mut m, a, b) = (Meter::default(), program("a"), program("b"));
        again(&mut m, &a, X, 30, 1);
        again(&mut m, &b, X, 5, 1);
        let drained = m.drain(0);
        assert_eq!(total(&drained, "a"), (30 * MB, 30 * MB));
        assert_eq!(total(&drained, "b"), (5 * MB, 5 * MB));
    }
    #[test]
    fn files_no_longer_written_are_forgotten() {
        let (mut m, a) = (Meter::default(), program("a"));
        again(&mut m, &a, X, 1, 5);
        m.drain(5);
        assert_eq!(m.files.len(), 1);
        m.drain(6);
        assert_eq!(m.files.len(), 0);
    }
    #[test]
    fn little_by_little_a_program_becomes_worth_a_look() {
        let (mut m, a) = (Meter::default(), program("a"));
        for _ in 0..9 {
            m.wrote(&a, MB / 10);
            assert!(m.drain(0).is_empty());
        }
        m.wrote(&a, MB / 10);
        assert_eq!(total(&m.drain(0), "a"), (MB, 0));
    }
    #[test]
    fn countless_files_do_not_fill_memory_or_hide_the_worst() {
        let (mut m, a) = (Meter::default(), program("a"));
        for n in 0..200_000u64 {
            m.write(&a, &format!(r"C:\once-{n}"), 10, Some(10), 1);
            m.write(&a, &format!(r"C:\twice-{}", n / 3), 10, Some(10), 1);
            if n % 1000 == 0 {
                m.write(&a, r"C:\worst", MB, Some(10), 1);
            }
            assert!(m.files.len() <= MOST_FILES);
        }
        assert_eq!(total(&m.drain(0), "a").1, 200 * MB);
    }
    #[test]
    fn many_files_added_to_for_days_do_not_fill_memory() {
        let (mut m, a) = (Meter::default(), program("a"));
        for hour in 0..60 {
            for n in 0..15_000 {
                m.write(&a, &format!("C:\\log-{n}"), 10, None, hour);
            }
            m.write(&a, r"C:\worst", 100 * MB, Some(MB), hour);
            m.drain(0);
            let parts: usize = m.files.values().map(|f| f.parts.len()).sum();
            assert!(parts <= MOST_PARTS_IN_ALL, "{parts}");
        }
        assert!(m.files.contains_key(r"c:\worst"));
    }
    #[test]
    fn equally_rewritten_files_are_not_all_forgotten() {
        let (mut m, a) = (Meter::default(), program("a"));
        for n in 0..=MOST_FILES {
            m.write(&a, &format!("C:\\same-{n}"), 100 * MB, Some(10), 1);
        }
        assert!((MOST_FILES / 4..=MOST_FILES / 2 + 1).contains(&m.files.len()));
    }
    #[test]
    fn countless_programs_do_not_fill_memory_or_hide_the_worst() {
        let (mut m, a) = (Meter::default(), program("a"));
        m.wrote(&a, 5 * MB);
        for n in 0..10_000 {
            m.write(&program(&format!("p{n}")), X, 10, Some(10), 1);
            assert!(m.written.len() <= MOST_PROGRAMS);
        }
        for n in 0..10_000 {
            m.wrote(&program(&format!("large{n}")), MB);
            assert!(m.written.len() <= MOST_PROGRAMS + 1);
        }
        assert_eq!(m.files[&key(X)].parts.len(), MOST_PARTS);
        assert_eq!(total(&m.drain(0), "a"), (5 * MB, 0));
    }
}
