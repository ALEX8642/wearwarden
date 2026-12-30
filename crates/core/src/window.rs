//! What each program rewrote in the last 24 hours the PC was awake.
use crate::{meter::Rewritten, sample::AppKey};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

const HOURS: usize = 24;
/// An hour counts as awake after this many ticks: in standby Windows wakes for moments only.
const TICKS: u32 = 10;
/// Bounds memory if a program rewrites a vast number of files.
const MOST_FILES: usize = 500;
/// Bounds memory over all programs: each counts as one, and so does each of its files.
const MOST_ENTRIES: usize = 10_000;
const OTHERS: &str = "(other files)";
/// With more than this, what is expected is remembered by folder, or for the whole program.
const MOST_PATTERNS: usize = 20;
const ANY_FILE: &str = "*";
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
    /// In how many of the 24 hours it was written.
    #[serde(default)]
    pub hours: u32,
}

/// Bytes by hour.
pub type Hours = BTreeMap<u32, u64>;

#[derive(Debug, Clone, Default)]
struct Files {
    path: String,
    size: u64,
    hours: Hours,
}

impl Files {
    fn written(&self) -> u64 {
        self.hours.values().sum()
    }

    fn absorb(&mut self, other: &Files) {
        self.size = self.size.max(other.size);
        add_hours(&mut self.hours, &other.hours);
    }
}

#[derive(Debug, Clone, Default)]
struct App {
    /// From before a restart, when the files are no longer known.
    restored: Hours,
    files: HashMap<String, Files>,
}

impl App {
    fn entries(&self) -> usize {
        1 + self.files.len()
    }

    fn written(&self) -> u64 {
        self.restored.values().sum::<u64>() + self.files.values().map(Files::written).sum::<u64>()
    }
}

/// Bytes an hour the user called expected, by file pattern, folder (`c:\acme\*`) or `*`.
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
    /// The hour now, and the ticks in it so far.
    ticks: (u32, u32),
    /// The last hour in which some writes were missed.
    lost: Option<u32>,
    apps: HashMap<AppKey, App>,
    /// At least as many as `apps` holds, counted again when it reaches the limit.
    entries: usize,
    expected: HashMap<AppKey, Expected>,
}

fn add_hours(to: &mut Hours, from: &Hours) {
    for (hour, bytes) in from {
        *to.entry(*hour).or_default() += bytes;
    }
}

/// The average over the hours that had any.
fn rate(hours: &Hours) -> u64 {
    hours.values().sum::<u64>() / hours.len().max(1) as u64
}

/// A path without what programs number their files with: `w-000011.db` becomes `w-#.db`, and so do
/// `w-3fa9c1.db` and other random names.
pub fn pattern(path: &str) -> String {
    let path = path.to_lowercase();
    let mut out = String::with_capacity(path.len());
    for part in path.split_inclusive(|c: char| !c.is_ascii_alphanumeric()) {
        let word = part.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
        let bytes = word.as_bytes();
        let is_digit = |i: usize| bytes[i].is_ascii_digit();
        let numbers = (0..bytes.len())
            .filter(|i| is_digit(*i) && (*i == 0 || !is_digit(i - 1)))
            .count();
        let hex = bytes.iter().all(u8::is_ascii_hexdigit);
        if numbers > 1 || (hex && (numbers > 0 || word.len() >= 4)) {
            out.push('#');
        } else {
            for c in word.chars() {
                if !c.is_ascii_digit() {
                    out.push(c);
                } else if !out.ends_with('#') {
                    out.push('#');
                }
            }
        }
        out.push_str(&part[word.len()..]);
    }
    out
}

fn folder(path: &str) -> String {
    let pattern = pattern(path);
    let end = pattern.rfind('\\').map_or(0, |at| at + 1);
    format!("{}{ANY_FILE}", &pattern[..end])
}

/// What the user expects that this file falls under.
fn covering(expected: &Expected, path: &str) -> Option<String> {
    let ways = [pattern(path), folder(path), ANY_FILE.into()];
    ways.into_iter().find(|p| expected.contains_key(p))
}

impl Window {
    /// Call about once a minute while the PC is awake.
    pub fn awake(&mut self, hour: u32) {
        if self.ticks.0 != hour {
            self.ticks = (hour, 0);
        }
        self.ticks.1 += 1;
        // Hours still to come mean the clock was wrong before.
        let clock_changed = self.awake.last().is_some_and(|last| *last > hour);
        if clock_changed || (self.ticks.1 >= TICKS && !self.awake.contains(&hour)) {
            self.awake.retain(|h| *h <= hour);
            self.count_hour(hour);
        }
    }

    fn count_hour(&mut self, hour: u32) {
        self.awake.insert(hour);
        while self.awake.len() > HOURS {
            self.awake.pop_first();
        }
        let first = self.awake.first().copied().unwrap_or(hour);
        let last = self.awake.last().copied().unwrap_or(hour);
        self.lost = self.lost.filter(|h| (first..=last).contains(h));
        let keep = |hours: &mut Hours| {
            hours.retain(|h, _| (first..=last).contains(h));
            !hours.is_empty()
        };
        self.apps.retain(|_, app| {
            app.files.retain(|_, f| keep(&mut f.hours));
            keep(&mut app.restored) || !app.files.is_empty()
        });
    }

    /// The latest hour counted.
    pub fn last(&self) -> u32 {
        self.awake.last().copied().unwrap_or(0)
    }

    /// Hours from the first one counted to the latest, asleep or not.
    pub fn span(&self) -> u32 {
        self.awake.first().map_or(0, |first| self.last() - first + 1)
    }

    /// The first hour that still matters.
    pub fn since(&self) -> u32 {
        match self.awake.first() {
            Some(first) if self.awake.len() == HOURS => *first,
            _ => 0,
        }
    }

    pub fn add(&mut self, app: &AppKey, new: &Rewritten) {
        if !self.awake.contains(&new.hour) {
            self.count_hour(new.hour);
        }
        self.entries += match self.apps.get(app) {
            None => 2,
            Some(app) => usize::from(!app.files.contains_key(&new.path.to_lowercase())),
        };
        if self.entries > MOST_ENTRIES {
            self.make_room();
        }
        let app = self.apps.entry(app.clone()).or_default();
        let mut file = Files {
            path: new.path.clone(),
            size: new.size,
            hours: Hours::from([(new.hour, new.bytes)]),
        };
        let mut key = new.path.to_lowercase();
        if app.files.len() >= MOST_FILES && !app.files.contains_key(&key) {
            // The smallest makes room, so that a file growing in small steps gets its name too.
            let least = app
                .files
                .iter()
                .filter(|(key, _)| *key != OTHERS)
                .min_by_key(|(_, f)| f.written())
                .map(|(key, _)| key.clone());
            if let Some(least) = least.and_then(|key| app.files.remove(&key)) {
                app.files.insert(key, file);
                file = least;
            }
            file.path = OTHERS.into();
            key = OTHERS.into();
        }
        app.files
            .entry(key)
            .and_modify(|f| f.absorb(&file))
            .or_insert(file);
    }

    /// Forgets the programs that rewrote least, until a quarter is free: any that matters grows
    /// past them before the next time.
    fn make_room(&mut self) {
        // The one about to be added counts too.
        self.entries = 2 + self.apps.values().map(App::entries).sum::<usize>();
        if self.entries <= MOST_ENTRIES {
            return;
        }
        let mut least: Vec<_> = self
            .apps
            .iter()
            .map(|(key, app)| (app.written(), key.clone()))
            .collect();
        least.sort_unstable_by_key(|(written, _)| *written);
        for (_, key) in least {
            if self.entries <= MOST_ENTRIES / 4 * 3 {
                break;
            }
            self.entries -= self.apps.remove(&key).map_or(0, |app| app.entries());
        }
    }

    /// Some writes in this hour were not seen.
    pub fn lost(&mut self, hour: u32) {
        self.count_hour(hour);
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
        let mut unexpected = Vec::new();
        let mut covered: HashMap<String, (Hours, Vec<&Files>)> = HashMap::new();
        for file in found.files.values() {
            match covering(expected, &file.path) {
                Some(p) => {
                    let together = covered.entry(p).or_default();
                    add_hours(&mut together.0, &file.hours);
                    together.1.push(file);
                }
                None => unexpected.push(file),
            }
        }
        for (p, (hours, files)) in covered {
            if rate(&hours) >= expected[&p].saturating_mul(REALERT_MULTIPLE) {
                unexpected.extend(files);
            }
        }
        unexpected
    }

    pub fn apps(&self) -> impl Iterator<Item = &AppKey> {
        self.apps.keys()
    }

    /// Bytes rewritten in each hour that had any, leaving out what the user expects.
    pub fn rewritten(&self, app: &AppKey) -> Hours {
        let mut hours = self.apps.get(app).map(|a| a.restored.clone()).unwrap_or_default();
        for file in self.unexpected(app) {
            add_hours(&mut hours, &file.hours);
        }
        hours
    }

    /// The files behind `rewritten`, worst first.
    pub fn files(&self, app: &AppKey) -> Vec<Rewrite> {
        let mut files: Vec<Rewrite> = self
            .unexpected(app)
            .into_iter()
            .map(|f| Rewrite {
                path: f.path.clone(),
                written: f.written(),
                size: f.size,
                hours: f.hours.len() as u32,
            })
            .collect();
        files.sort_by(|a, b| b.written.cmp(&a.written).then_with(|| a.path.cmp(&b.path)));
        files
    }

    /// The user expects what `app` rewrites now, and the files `listed` in the alert they answered.
    pub fn expect(&mut self, app: &AppKey, listed: &[Rewrite]) {
        let mut files: Vec<(String, Hours)> = self
            .unexpected(app)
            .into_iter()
            .map(|f| (f.path.clone(), f.hours.clone()))
            .collect();
        // After a restart the alert may be all that still knows them.
        let known = self.apps.get(app).map(|a| &a.files);
        for f in listed {
            if !known.is_some_and(|known| known.contains_key(&f.path.to_lowercase())) {
                let hours = f.hours.max(1);
                files.push((
                    f.path.clone(),
                    (0..hours).map(|h| (h, f.written / u64::from(hours))).collect(),
                ));
            }
        }
        let expected = self.expected.entry(app.clone()).or_default();
        let room = MOST_PATTERNS * 5 - expected.len().min(MOST_PATTERNS * 5);
        let anything = |_: &str| ANY_FILE.to_string();
        let ways: [&dyn Fn(&str) -> String; 3] = [&pattern, &folder, &anything];
        for way in ways {
            let mut rates: HashMap<String, Hours> = HashMap::new();
            for (path, hours) in &files {
                add_hours(rates.entry(way(path)).or_default(), hours);
            }
            let whole_program = rates.len() == 1 && rates.contains_key(ANY_FILE);
            // Files without a folder, such as the others, can only be covered with all the rest.
            let partly = rates.contains_key(OTHERS) || rates.contains_key(ANY_FILE);
            if !whole_program && (partly || rates.len() > MOST_PATTERNS.min(room)) {
                continue;
            }
            for (pattern, hours) in rates {
                let e = expected.entry(pattern).or_default();
                *e = rate(&hours).max(1).max(*e);
            }
            break;
        }
        if let Some(app) = self.apps.get_mut(app) {
            // It cannot be told apart from what was just answered.
            app.restored.clear();
        }
    }

    /// What the user expects of `app` goes up to what those files are at now, within reason: they
    /// `answered` before the burst was over.
    pub fn settle(&mut self, app: &AppKey, answered: &Expected) {
        let (Some(found), Some(expected)) = (self.apps.get(app), self.expected.get_mut(app)) else {
            return;
        };
        let mut rates: HashMap<String, Hours> = HashMap::new();
        for file in found.files.values() {
            if let Some(p) = covering(expected, &file.path) {
                add_hours(rates.entry(p).or_default(), &file.hours);
            }
        }
        for (pattern, hours) in rates {
            let most = answered
                .get(&pattern)
                .map_or(0, |a| a.saturating_mul(REALERT_MULTIPLE));
            let e = expected.entry(pattern).or_default();
            *e = rate(&hours).min(most).max(*e);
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
            .map(|app| (app.clone(), self.rewritten(app).into_iter().collect::<Vec<_>>()))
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
        self.entries += kept.apps.len();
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
            hour,
        };
        w.add(&app(), &new);
    }
    fn stay_awake(w: &mut Window, hour: u32) {
        for _ in 0..TICKS {
            w.awake(hour);
        }
    }
    /// Answer an alert that lists the 20 worst files.
    fn expect(w: &mut Window) {
        let mut files = w.files(&app());
        files.truncate(20);
        w.expect(&app(), &files);
        assert!(w.rewritten(&app()).is_empty());
    }
    fn total(w: &Window) -> u64 {
        w.rewritten(&app()).values().sum()
    }

    #[test]
    fn numbers_case_and_random_names_do_not_make_another_pattern() {
        for (a, b) in [
            (r"C:\S\w-000011.db", r"c:\s\W-12.db"),
            (r"C:\S\3fa9c1.tmp", r"C:\S\00beef.tmp"),
            (r"C:\S\3fa9c1.tmp", r"C:\S\facade.tmp"),
            (r"C:\S\x7k2q9.tmp", r"C:\S\1b2zz3.tmp"),
            (
                r"C:\S\{0a1b2c3d-abcd-4f5a-9b8c-7d6e5f4a3b2c}.bin",
                r"C:\S\{ffffffff-1234-beef-aaaa-000000000000}.bin",
            ),
        ] {
            assert_eq!(pattern(a), pattern(b));
        }
        for (a, b) in [
            (r"C:\w-1.db", r"C:\w-1.db-wal"),
            (r"C:\index.json", r"C:\state.json"),
            (r"C:\a\x.db", r"C:\b\x.db"),
        ] {
            assert_ne!(pattern(a), pattern(b));
        }
        assert_eq!(pattern(r"C:\Prüfung\é1.db"), r"c:\prüfung\é#.db");
        assert_eq!(folder(r"C:\S\7\x.db"), r"c:\s\#\*");
    }
    #[test]
    fn only_awake_hours_count_towards_the_window() {
        let mut w = Window::default();
        assert_eq!(w.since(), 0);
        for day in 0..6 {
            for hour in 0..4 {
                write(&mut w, day * 24 + hour, "x", MB);
            }
        }
        assert_eq!((w.rewritten(&app()).len(), total(&w)), (24, 24 * MB));
        assert_eq!(w.since(), 0);
        stay_awake(&mut w, 200);
        assert_eq!((w.rewritten(&app()).len(), w.since()), (23, 1));
    }
    #[test]
    fn waking_for_a_moment_does_not_count_as_an_hour() {
        let mut w = Window::default();
        write(&mut w, 0, "x", MB);
        for hour in 1..100 {
            for _ in 1..TICKS {
                w.awake(hour);
            }
        }
        assert_eq!(total(&w), MB);
        assert_eq!(w.awake.len(), 1);
    }
    #[test]
    fn a_program_that_stopped_is_forgotten() {
        let mut w = Window::default();
        write(&mut w, 0, "x", MB);
        for hour in 1..=24 {
            stay_awake(&mut w, hour);
        }
        assert!(w.apps.is_empty());
    }
    #[test]
    fn writes_from_earlier_hours_keep_their_hour() {
        let mut w = Window::default();
        write(&mut w, 5, "x", MB);
        let earlier = Rewritten {
            path: "x".into(),
            size: MB,
            bytes: 2 * MB,
            hour: 3,
        };
        w.add(&app(), &earlier);
        assert_eq!(w.rewritten(&app()), Hours::from([(3, 2 * MB), (5, MB)]));
    }
    #[test]
    fn a_clock_that_was_ahead_does_not_blind_the_window() {
        let mut w = Window::default();
        for hour in 1_000_000..1_000_030 {
            write(&mut w, hour, "x", MB);
        }
        write(&mut w, 10, "x", MB);
        write(&mut w, 11, "x", MB);
        assert_eq!(w.rewritten(&app()), Hours::from([(10, MB), (11, MB)]));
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
            assert_eq!(total(&w), 0, "{hour}");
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
        assert_eq!(total(&w), 7 * MB);
        assert_eq!(w.files(&app())[0].path, "other.log");
        for hour in 7..40 {
            write(&mut w, hour, "w-11.db", 1300 * MB);
        }
        assert!(total(&w) > 20_000 * MB);
    }
    #[test]
    fn expected_covers_many_files_by_folder_but_not_other_folders() {
        let mut w = Window::default();
        let letter = |n: u32| (b'g' + (n % 20) as u8) as char;
        for hour in 0..6 {
            for n in 0..100 {
                let name = format!(r"C:\Acme\{}{}zz.tmp", letter(n), letter(n / 20));
                write(&mut w, hour, &name, 4 * MB);
            }
        }
        expect(&mut w);
        assert_eq!(w.expected[&app()].keys().collect::<Vec<_>>(), [r"c:\acme\*"]);
        write(&mut w, 6, r"C:\Acme\new.tmp", 400 * MB);
        assert_eq!(total(&w), 0);
        write(&mut w, 6, r"C:\Elsewhere\new.tmp", 400 * MB);
        assert_eq!(total(&w), 400 * MB);
    }
    #[test]
    fn countless_expected_files_cover_the_program_up_to_three_times() {
        let mut w = Window::default();
        for hour in 0..6 {
            for n in 0..1000 {
                write(&mut w, hour, &format!(r"C:\{n}\f"), MB);
            }
        }
        expect(&mut w);
        write(&mut w, 6, r"D:\big", 100 * MB);
        assert_eq!(total(&w), 0);
        for hour in 7..40 {
            write(&mut w, hour, r"D:\big", 3_100 * MB);
        }
        assert!(total(&w) > 0);
    }
    #[test]
    fn answers_do_not_pile_up_without_end() {
        let mut w = Window::default();
        let letters = |n: u32| {
            let l = |n: u32| (b'g' + (n % 20) as u8) as char;
            [l(n), l(n / 20), l(n / 400)].iter().collect::<String>()
        };
        for n in 0..1000 {
            write(&mut w, n, &format!(r"C:\{}\f", letters(n)), MB);
            if total(&w) > 0 {
                expect(&mut w);
            }
        }
        assert!(w.expected[&app()].len() <= MOST_PATTERNS * 5 + 1);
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
        assert_eq!((again.rewritten(&app()).len(), total(&again)), (6, 2_400 * MB));
        // All six hours are answered for, not only the one since the restart.
        expect(&mut again);
        write(&mut again, 6, r"C:\secret.db", 900 * MB);
        assert_eq!(total(&again), 0);
    }
    #[test]
    fn small_totals_are_not_kept_but_others_are() {
        let mut w = Window::default();
        write(&mut w, 0, "x", 9 * MB);
        assert!(w.keep().apps.is_empty());
        write(&mut w, 0, "x", MB);
        assert_eq!(w.keep().apps.len(), 1);
    }
    #[test]
    fn an_alert_from_before_a_restart_says_what_was_expected() {
        let mut w = Window::default();
        let listed = [Rewrite {
            path: r"C:\a.db".into(),
            written: 2_400 * MB,
            size: MB,
            hours: 1,
        }];
        w.expect(&app(), &listed);
        for hour in 0..24 {
            write(&mut w, hour, r"C:\a.db", 2_400 * MB);
        }
        assert_eq!(total(&w), 0);
    }
    #[test]
    fn lost_events_matter_only_while_in_the_window() {
        let mut w = Window::default();
        stay_awake(&mut w, 0);
        w.lost(0);
        stay_awake(&mut w, 1);
        assert!(w.is_partial());
        for hour in 2..=24 {
            stay_awake(&mut w, hour);
        }
        assert!(!w.is_partial());
    }
    #[test]
    fn a_file_that_grows_in_small_steps_gets_its_name() {
        let mut w = Window::default();
        for n in 0..MOST_FILES {
            write(&mut w, 0, &format!("f{n}"), 10 * MB);
        }
        for _ in 0..100 {
            write(&mut w, 0, "culprit.db", 7 * MB);
        }
        assert_eq!(w.files(&app())[0].path, "culprit.db");
    }
    #[test]
    fn countless_files_are_counted_together_and_the_worst_keeps_its_name() {
        let mut w = Window::default();
        for n in 0..5_000 {
            write(&mut w, 0, &format!("f{n}"), MB);
        }
        write(&mut w, 0, "culprit.db", 5_000 * MB);
        assert_eq!(total(&w), 10_000 * MB);
        let files = w.files(&app());
        assert_eq!(files.len(), MOST_FILES + 1);
        assert_eq!(
            (files[0].path.as_str(), files[1].path.as_str()),
            ("culprit.db", OTHERS)
        );
    }
    #[test]
    fn countless_programs_do_not_fill_memory_or_hide_the_worst() {
        let mut w = Window::default();
        for n in 0..30_000 {
            let new = Rewritten {
                path: format!("f{n}"),
                size: 1,
                bytes: 1_000,
                hour: 0,
            };
            let program = AppKey {
                publisher: None,
                program: format!("{n}.exe"),
            };
            w.add(&program, &new);
            write(&mut w, 0, "culprit.db", 1_000);
            let entries: usize = if n % 1_000 == 0 {
                w.apps.values().map(App::entries).sum()
            } else {
                0
            };
            assert!(entries <= MOST_ENTRIES, "{entries}");
        }
        assert_eq!(total(&w), 30_000_000);
    }
}
