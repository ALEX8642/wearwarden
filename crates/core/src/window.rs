//! What each program rewrote in the last 24 hours the PC was awake.
use crate::{meter::Rewritten, sample::AppKey};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

const HOURS: usize = 24;
/// Bounds memory if a program rewrites a vast number of files.
const MOST_FILES: usize = 500;
const OTHERS: &str = "(other files)";
/// How far over what the user expected is worth saying again.
const REALERT_MULTIPLE: u64 = 3;
/// Less than this over the whole window is not kept across restarts.
const WORTH_KEEPING: u64 = 10_000_000;

/// A file that was written many times over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rewrite {
    pub path: String,
    pub written: u64,
    pub size: u64,
}

type Hours = BTreeMap<u32, u64>;

#[derive(Debug, Clone, Default)]
struct Files {
    path: String,
    size: u64,
    hours: Hours,
}

#[derive(Debug, Clone, Default)]
struct App {
    /// From before a restart, when the files are no longer known.
    restored: Hours,
    files: HashMap<String, Files>,
}

/// Bytes an hour the user called expected, by file pattern.
pub type Expected = BTreeMap<String, u64>;

/// What is kept across restarts: totals only, no file names.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    awake: BTreeSet<u32>,
    lost: Option<u32>,
    apps: Vec<(AppKey, Vec<(u32, u64)>)>,
}

#[derive(Debug, Clone, Default)]
pub struct Window {
    awake: BTreeSet<u32>,
    /// The last hour in which some writes were missed.
    lost: Option<u32>,
    apps: HashMap<AppKey, App>,
    expected: HashMap<AppKey, Expected>,
}

/// A path without its numbers, as programs number their files: `w-000011.db` becomes `w-#.db`.
pub fn pattern(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.to_lowercase().chars() {
        if !c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('#') {
            out.push('#');
        }
    }
    out
}

impl Window {
    /// The PC is awake in this hour. Hours count up from any start.
    pub fn awake(&mut self, hour: u32) {
        if self.awake.last() == Some(&hour) {
            return;
        }
        // Hours still to come mean the clock was wrong before.
        self.awake.retain(|h| *h <= hour);
        self.awake.insert(hour);
        while self.awake.len() > HOURS {
            self.awake.pop_first();
        }
        let first = self.awake.first().copied().unwrap_or(hour);
        self.lost = self.lost.filter(|h| (first..=hour).contains(h));
        let keep = |hours: &mut Hours| {
            hours.retain(|h, _| (first..=hour).contains(h));
            !hours.is_empty()
        };
        self.apps.retain(|_, app| {
            app.files.retain(|_, f| keep(&mut f.hours));
            keep(&mut app.restored) || !app.files.is_empty()
        });
    }

    pub fn add(&mut self, app: &AppKey, hour: u32, new: &Rewritten) {
        let app = self.apps.entry(app.clone()).or_default();
        let mut key = new.path.to_lowercase();
        let mut path = new.path.as_str();
        if app.files.len() >= MOST_FILES && !app.files.contains_key(&key) {
            (key, path) = (OTHERS.into(), OTHERS);
        }
        let file = app.files.entry(key).or_insert_with(|| Files {
            path: path.to_string(),
            ..Files::default()
        });
        file.size = file.size.max(new.size);
        *file.hours.entry(hour).or_default() += new.bytes;
    }

    /// Some writes in this hour were not seen.
    pub fn lost(&mut self, hour: u32) {
        self.lost = Some(hour);
    }

    /// Whether the figures may be too low.
    pub fn is_partial(&self) -> bool {
        self.lost.is_some()
    }

    /// The files of `app` the user has not called expected, or that now go far beyond that.
    fn unexpected<'a>(&'a self, app: &AppKey) -> Vec<&'a Files> {
        let Some(found) = self.apps.get(app) else {
            return Vec::new();
        };
        let Some(expected) = self.expected.get(app) else {
            return found.files.values().collect();
        };
        let mut patterns: HashMap<String, (Hours, Vec<&Files>)> = HashMap::new();
        for file in found.files.values() {
            let p = patterns.entry(pattern(&file.path)).or_default();
            for (hour, bytes) in &file.hours {
                *p.0.entry(*hour).or_default() += bytes;
            }
            p.1.push(file);
        }
        patterns
            .into_iter()
            .filter(|(pattern, (hours, _))| {
                let limit = expected
                    .get(pattern)
                    .map_or(0, |rate| rate.saturating_mul(REALERT_MULTIPLE));
                hours.values().sum::<u64>() / hours.len().max(1) as u64 >= limit
            })
            .flat_map(|(_, (_, files))| files)
            .collect()
    }

    fn hours(&self, app: &AppKey) -> Hours {
        let mut hours = self.apps.get(app).map(|a| a.restored.clone()).unwrap_or_default();
        for file in self.unexpected(app) {
            for (hour, bytes) in &file.hours {
                *hours.entry(*hour).or_default() += bytes;
            }
        }
        hours
    }

    /// Bytes rewritten in each hour that had any, leaving out what the user expects.
    pub fn rewritten(&self, app: &AppKey) -> Vec<u64> {
        self.hours(app).into_values().collect()
    }

    /// The files behind `rewritten`, worst first.
    pub fn files(&self, app: &AppKey) -> Vec<Rewrite> {
        let mut files: Vec<Rewrite> = self
            .unexpected(app)
            .into_iter()
            .map(|f| Rewrite {
                path: f.path.clone(),
                written: f.hours.values().sum::<u64>().saturating_add(f.size),
                size: f.size,
            })
            .collect();
        files.sort_by(|a, b| b.written.cmp(&a.written).then_with(|| a.path.cmp(&b.path)));
        files
    }

    /// The user expects these files to be rewritten: `rewritten` bytes in all over `hours` hours.
    pub fn expect(&mut self, app: &AppKey, files: &[Rewrite], rewritten: u64, hours: u32) {
        let listed: u64 = files.iter().map(|f| f.written).sum();
        let mut by_pattern: HashMap<String, u64> = HashMap::new();
        for f in files {
            *by_pattern.entry(pattern(&f.path)).or_default() += f.written;
        }
        let hourly = rewritten as f64 / f64::from(hours.max(1));
        let expected = self.expected.entry(app.clone()).or_default();
        for (pattern, written) in by_pattern {
            let rate = (hourly * written as f64 / listed.max(1) as f64) as u64;
            let e = expected.entry(pattern).or_default();
            *e = rate.max(1).max(*e);
        }
        if let Some(app) = self.apps.get_mut(app) {
            // It cannot be told apart from what was just answered.
            app.restored.clear();
        }
    }

    pub fn expected(&self) -> Vec<(&AppKey, &Expected)> {
        let mut all: Vec<_> = self.expected.iter().collect();
        all.sort_by(|a, b| (&a.0.program, &a.0.publisher).cmp(&(&b.0.program, &b.0.publisher)));
        all
    }

    pub fn set_expected(&mut self, expected: Vec<(AppKey, Expected)>) {
        self.expected = expected.into_iter().collect();
    }

    pub fn keep(&self) -> Kept {
        let mut apps: Vec<_> = self
            .apps
            .keys()
            .map(|app| (app.clone(), self.hours(app).into_iter().collect::<Vec<_>>()))
            .filter(|(_, hours)| hours.iter().map(|h| h.1).sum::<u64>() >= WORTH_KEEPING)
            .collect();
        apps.sort_by(|a, b| (&a.0.program, &a.0.publisher).cmp(&(&b.0.program, &b.0.publisher)));
        Kept {
            awake: self.awake.clone(),
            lost: self.lost,
            apps,
        }
    }

    pub fn restore(&mut self, kept: Kept) {
        self.awake = kept.awake;
        self.lost = kept.lost;
        for (app, hours) in kept.apps {
            self.apps.entry(app).or_default().restored = hours.into_iter().collect();
        }
    }

    /// Forget everything, including what the user expects.
    pub fn clear(&mut self) {
        *self = Self {
            awake: std::mem::take(&mut self.awake),
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1_000_000;

    fn app() -> AppKey {
        AppKey {
            publisher: Some("Acme".into()),
            program: "a.exe".into(),
        }
    }
    fn write(w: &mut Window, hour: u32, path: &str, bytes: u64) {
        w.awake(hour);
        let new = Rewritten {
            path: path.into(),
            size: MB,
            bytes,
        };
        w.add(&app(), hour, &new);
    }
    fn expect(w: &mut Window) {
        let hours = w.rewritten(&app());
        let files = w.files(&app());
        w.expect(&app(), &files, hours.iter().sum(), hours.len() as u32);
    }

    #[test]
    fn numbers_and_case_do_not_make_another_pattern() {
        assert_eq!(pattern(r"C:\S\w-000011.db"), pattern(r"c:\s\W-12.db"));
        assert_ne!(pattern(r"C:\w-1.db"), pattern(r"C:\w-1.db-wal"));
    }
    #[test]
    fn only_awake_hours_count_towards_the_window() {
        let mut w = Window::default();
        for day in 0..6 {
            for hour in 0..4 {
                write(&mut w, day * 24 + hour, "x", MB);
            }
        }
        assert_eq!(w.rewritten(&app()), [MB; 24]);
        w.awake(200);
        assert_eq!(w.rewritten(&app()).len(), 23);
    }
    #[test]
    fn a_program_that_stopped_is_forgotten() {
        let mut w = Window::default();
        write(&mut w, 0, "x", MB);
        for hour in 1..=24 {
            w.awake(hour);
        }
        assert!(w.apps.is_empty());
    }
    #[test]
    fn a_clock_that_was_ahead_does_not_blind_the_window() {
        let mut w = Window::default();
        for hour in 1_000_000..1_000_030 {
            write(&mut w, hour, "x", MB);
        }
        write(&mut w, 10, "x", MB);
        write(&mut w, 11, "x", MB);
        assert_eq!(w.rewritten(&app()), [MB; 2]);
    }
    #[test]
    fn expected_covers_a_full_day_at_the_same_rate_and_renumbered_files() {
        let mut w = Window::default();
        for hour in 0..6 {
            write(&mut w, hour, "w-11.db", 400 * MB);
        }
        expect(&mut w);
        for hour in 6..60 {
            write(&mut w, hour, "w-12.db", 500 * MB);
            assert!(w.rewritten(&app()).is_empty(), "{hour}");
        }
    }
    #[test]
    fn three_times_the_rate_or_another_file_is_heard_again() {
        let mut w = Window::default();
        for hour in 0..6 {
            write(&mut w, hour, "w-11.db", 400 * MB);
        }
        expect(&mut w);
        write(&mut w, 6, "other.log", 7 * MB);
        assert_eq!(w.rewritten(&app()), [7 * MB]);
        assert_eq!(w.files(&app())[0].path, "other.log");
        for hour in 7..40 {
            write(&mut w, hour, "w-11.db", 1300 * MB);
        }
        assert!(w.rewritten(&app()).iter().sum::<u64>() > 20_000 * MB);
    }
    #[test]
    fn expected_scales_to_files_the_alert_did_not_list() {
        let mut w = Window::default();
        for hour in 0..6 {
            for n in 0..100 {
                write(&mut w, hour, &format!("{n}.tmp"), 4 * MB);
            }
        }
        let mut files = w.files(&app());
        files.truncate(20);
        w.expect(&app(), &files, 2400 * MB, 6);
        assert!(w.rewritten(&app()).is_empty());
    }
    #[test]
    fn a_restart_keeps_totals_but_no_file_names() {
        let mut w = Window::default();
        for hour in 0..5 {
            write(&mut w, hour, r"C:\secret.db", 400 * MB);
        }
        w.lost(3);
        let text = serde_json::to_string(&w.keep()).unwrap();
        assert!(!text.contains("secret"));
        let mut again = Window::default();
        again.restore(serde_json::from_str(&text).unwrap());
        assert!(again.is_partial());
        write(&mut again, 5, r"C:\secret.db", 400 * MB);
        assert_eq!(again.rewritten(&app()), [400 * MB; 6]);
        // All six hours are answered for, not only the one since the restart.
        let files = again.files(&app());
        again.expect(&app(), &files, 2400 * MB, 6);
        write(&mut again, 6, r"C:\secret.db", 900 * MB);
        assert!(again.rewritten(&app()).is_empty());
    }
    #[test]
    fn lost_events_matter_only_while_in_the_window() {
        let mut w = Window::default();
        w.awake(0);
        w.lost(0);
        w.awake(1);
        assert!(w.is_partial());
        for hour in 2..=24 {
            w.awake(hour);
        }
        assert!(!w.is_partial());
    }
    #[test]
    fn countless_files_are_counted_together() {
        let mut w = Window::default();
        for n in 0..5_000 {
            write(&mut w, 0, &format!("f{n}"), MB);
        }
        assert_eq!(w.rewritten(&app()), [5_000 * MB]);
        assert_eq!(w.files(&app()).len(), MOST_FILES + 1);
        assert_eq!(w.files(&app())[0].path, OTHERS);
    }
}
