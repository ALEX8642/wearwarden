//! Where a program's writing went, by folder. Folders with little in them are counted with the one
//! above, so thousands of temporary folders become the one that holds them all.
use serde::{Deserialize, Serialize};
use std::{cmp::Reverse, collections::HashMap};

/// Bounds memory for each program.
const MOST_FOLDERS: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    /// Ends with a backslash.
    pub folder: String,
    pub written: u64,
    /// If one file there got more than all the others together, it is this one, and at least this much
    /// went to it. Otherwise this is any of them. It can be further down, as in `sub\x.db`.
    pub file: String,
    pub file_written: u64,
    /// How far `file` is ahead of the others.
    #[serde(skip)]
    lead: u64,
}

impl Place {
    pub fn new(path: &str, bytes: u64) -> Self {
        let start = path.rfind('\\').map_or(0, |at| at + 1);
        Self {
            folder: path[..start].into(),
            written: bytes,
            file: path[start..].into(),
            file_written: bytes,
            lead: bytes,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Places(HashMap<String, Place>);

/// `C:\a\b\` becomes `C:\a\`. A drive has nothing above it.
fn above(folder: &str) -> Option<&str> {
    let end = folder.strip_suffix('\\')?.rfind('\\')?;
    // Nothing may be left of a network or device path but its start.
    (!folder[..end].trim_matches('\\').is_empty()).then(|| &folder[..=end])
}

impl Places {
    pub fn add(&mut self, path: &str, bytes: u64) {
        self.put(Place::new(path, bytes));
        self.keep_small();
    }

    pub fn absorb(&mut self, other: Places) {
        for place in other.0.into_values() {
            self.put(place);
        }
        self.keep_small();
    }

    fn put(&mut self, new: Place) {
        let Some(place) = self.0.get_mut(&new.folder.to_lowercase()) else {
            self.0.insert(new.folder.to_lowercase(), new);
            return;
        };
        place.written = place.written.saturating_add(new.written);
        // A majority vote, so that one name for each folder is enough to remember.
        if new.file.eq_ignore_ascii_case(&place.file) {
            place.file_written = place.file_written.saturating_add(new.file_written);
            place.lead = place.lead.saturating_add(new.lead);
        } else if new.lead > place.lead {
            (place.file, place.file_written) = (new.file, new.file_written);
            place.lead = new.lead - place.lead;
        } else {
            place.lead -= new.lead;
        }
    }

    pub fn total(&self) -> u64 {
        self.0.values().fold(0, |sum, p| sum.saturating_add(p.written))
    }

    fn keep_small(&mut self) {
        if self.0.len() > MOST_FOLDERS {
            self.merge(self.total() / (MOST_FOLDERS as u64 / 2));
        }
    }

    /// Count folders holding less than this with the one above them, from the deepest up.
    fn merge(&mut self, least: u64) {
        let depth = |folder: &str| folder.matches('\\').count();
        let deepest = self.0.keys().map(|f| depth(f)).max().unwrap_or(0);
        for level in (1..=deepest).rev() {
            let small: Vec<String> = self
                .0
                .iter()
                .filter(|(key, p)| depth(key) == level && p.written < least && above(key).is_some())
                .map(|(key, _)| key.clone())
                .collect();
            for key in small {
                let Some(mut place) = self.0.remove(&key) else {
                    continue;
                };
                let end = above(&place.folder).unwrap_or_default().len();
                // Files in different folders are different files, whatever they are called.
                place.file.insert_str(0, &place.folder[end..]);
                place.folder.truncate(end);
                self.put(place);
            }
        }
    }

    /// Up to this many folders that each hold a tenth of it or more, the largest first.
    pub fn top(&self, most: usize) -> Vec<Place> {
        let least = (self.total() / 10).max(1);
        let mut merged = self.clone();
        merged.merge(least);
        let mut top: Vec<Place> = merged.0.into_values().filter(|p| p.written >= least).collect();
        top.sort_by(|a, b| (Reverse(a.written), &a.folder).cmp(&(Reverse(b.written), &b.folder)));
        top.truncate(most);
        top
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1_000_000;

    fn top(places: &Places) -> Vec<(String, u64, String)> {
        let all = places.top(3).into_iter();
        all.map(|p| (p.folder, p.written / MB, p.file)).collect()
    }

    #[test]
    fn names_the_folder_and_its_largest_file() {
        let mut p = Places::default();
        p.add(r"C:\Acme\big.db", 70 * MB);
        p.add(r"C:\ACME\big.db", 10 * MB);
        p.add(r"C:\Acme\small.db", 5 * MB);
        p.add(r"D:\x\log.txt", 15 * MB);
        let expected = [
            (r"C:\Acme\".into(), 85, "big.db".into()),
            (r"D:\x\".into(), 15, "log.txt".into()),
        ];
        assert_eq!(top(&p), expected);
        assert_eq!(p.top(1)[0].file_written, 80 * MB);
    }
    #[test]
    fn countless_small_folders_become_the_one_that_holds_them() {
        let mut p = Places::default();
        for n in 0..10_000 {
            p.add(&format!(r"C:\Windows\Temp\{n:x}\scan.tmp"), MB);
            assert!(p.0.len() <= MOST_FOLDERS + 1);
        }
        p.add(r"C:\Acme\big.db", 5_000 * MB);
        assert_eq!(p.total(), 15_000 * MB, "nothing gets lost");
        let found = top(&p);
        assert_eq!((found[0].0.as_str(), found[0].1), (r"C:\Windows\Temp\", 10_000));
        assert_eq!((found[1].0.as_str(), found[1].1), (r"C:\Acme\", 5_000));
    }
    #[test]
    fn little_ones_everywhere_end_at_the_drive() {
        let mut p = Places::default();
        for n in 0..40 {
            p.add(&format!(r"C:\{n}\x"), MB);
        }
        let found = &p.top(3)[0];
        assert_eq!((found.folder.as_str(), found.written), (r"C:\", 40 * MB));
        assert!(found.file.ends_with(r"\x"), "{found:?}");
        assert!(
            found.file_written < 20 * MB,
            "each folder has its own x: {found:?}"
        );
    }
    #[test]
    fn odd_paths_do_no_harm() {
        let mut p = Places::default();
        for path in [
            "",
            "x",
            r"\",
            r"\\",
            r"C:\",
            r"\\server\share\x",
            r"\Device\Mup\x",
            "\u{e9}\\\u{130}",
        ] {
            for n in 0..60 {
                p.add(path, 1);
                p.add(&format!(r"{path}\{n}\y"), 1);
            }
        }
        assert_eq!(p.total(), 8 * 120);
        p.top(3);
        assert!(Places::default().top(3).is_empty());
    }
    #[test]
    fn the_file_that_got_most_is_found_among_many() {
        let mut p = Places::default();
        for n in 0..1_000 {
            p.add(&format!(r"C:\a\{n}"), 2 * MB);
            p.add(r"C:\a\big", 3 * MB);
        }
        let place = &p.top(1)[0];
        assert_eq!(place.file, "big");
        assert!(place.file_written * 2 >= place.written, "{place:?}");
    }
    #[test]
    fn two_can_be_put_together() {
        let (mut a, mut b) = (Places::default(), Places::default());
        a.add(r"C:\a\1", 5 * MB);
        b.add(r"C:\a\2", 7 * MB);
        a.absorb(b);
        assert_eq!(top(&a), [(r"C:\a\".into(), 12, "2".into())]);
    }
}
