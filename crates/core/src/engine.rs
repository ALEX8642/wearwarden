//! Every decision the service makes. It does no I/O of its own beyond the store, and it saves
//! only on first install, day change, a new alert, a day of much rewriting, a user action, and when told to.
use crate::diag::Code;
use crate::{
    guard::redact_other_users,
    index::{parse_index, Exclusions, Explanation, Index, Problem},
    meter::Rewritten,
    paths::known_folders,
    places::{Place, Places},
    protocol::{Nearest, Notice, Request, Response},
    rules::{
        habit, habit_days, is_rewriting, judge, Reason, Sensitivity, HABIT_A_DAY, IN_AN_HOUR,
        REWRITING_HOURS, REWRITING_TOTAL,
    },
    sample::AppKey,
    scrub::{scrub_path, share_text, Signature},
    store::{error_number, Store, KEEP_DAYS},
    window::{Expected, Hours, Kept, Rewrite, Window},
};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

const MAX_ALERTS: usize = 50;
/// Files listed in one alert, worst first.
const MAX_FILES: usize = 20;
/// Bytes rewritten before a file is named in an alert about how much was written.
const WORTH_NAMING: u64 = 100_000_000;
/// Folders named in an alert about how much was written.
const MAX_PLACES: usize = 3;
/// Programs whose folders are remembered. Those that wrote least make room.
const MOST_PLACED: usize = 200;
/// Days of an app's own history before its "normal" is quoted.
const TYPICAL_AFTER: usize = 7;
// What is kept across restarts, by name.
const ALERTS: &str = "alerts";
/// Not "index", which earlier versions kept without explanations.
const INDEX: &str = "index_v2";
const SENSITIVITY: &str = "sensitivity";
const EXCLUSIONS: &str = "exclusions";
const REWRITING: &str = "rewriting";
const EXPECTED_FILES: &str = "expected_files";
const RAISED: &str = "raised";
const HABITS: &str = "habits";
const TOLD: &str = "told";
/// Hours before a program that goes on rewriting is reported again: about daily, not at midnight.
const REWRITING_AGAIN_AFTER: u32 = 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Alert {
    pub id: u64,
    pub app: AppKey,
    pub today: u64,
    pub typical: Option<u64>,
    pub reason: Option<Reason>,
    pub rewrites: Vec<Rewrite>,
    /// Where most of it went, if how much it wrote is news.
    #[serde(default)]
    pub places: Vec<Place>,
    /// The version of the program, if it says so.
    #[serde(default)]
    pub version: Option<String>,
    /// What the system drive says it has written in its life, if it can be read.
    #[serde(default)]
    pub drive_total: Option<u64>,
    #[serde(default)]
    pub day: u32,
    /// Bytes rewritten in the last 24 hours of use, and in how many of those hours.
    #[serde(default)]
    pub rewritten: u64,
    #[serde(default)]
    pub hours: u32,
    /// Rewriting alone is reason enough for this alert.
    #[serde(default)]
    pub rewriting: bool,
    /// On how many of the last seven days it rewrote a lot, if that is why, or 0.
    #[serde(default)]
    pub days: u32,
    /// Some writes were missed, so the figures are minimums.
    #[serde(default)]
    pub at_least: bool,
    /// What the community list says about these files. Filled in when asked for, never saved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known: Vec<Explanation>,
    /// The known problem of this program in the version it has. Filled in when asked for, never saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<Problem>,
    /// What it writes in a day of 24 hours, as far as is known now. Filled in when asked for, never saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a_day: Option<u64>,
}

/// What one program wrote to files since the last tick.
#[derive(Debug, Clone, PartialEq)]
pub struct Activity {
    pub app: AppKey,
    pub written: u64,
    pub rewritten: Vec<Rewritten>,
    pub places: Places,
}

/// Looked up only when there is something to say.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub version: Option<String>,
    pub drive_total: Option<u64>,
}

/// When a program was last reported, so that a restart does not repeat it.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
struct Raised {
    /// The day, or 0.
    volume: u32,
    /// The hour, or 0.
    rewriting: u32,
}

impl Raised {
    fn rewriting_lately(self, hour: u32) -> bool {
        // An hour still to come means the clock was wrong before.
        self.rewriting != 0
            && hour
                .checked_sub(self.rewriting)
                .is_some_and(|ago| ago < REWRITING_AGAIN_AFTER)
    }
}

/// On which days programs rewrote a lot. No file names.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Habits {
    day: u32,
    /// The first hour that is wholly of this day, or the first one seen.
    first: u32,
    /// The hour now.
    last: u32,
    days: Vec<(AppKey, BTreeSet<u32>)>,
}

impl Habits {
    fn start(&mut self, day: u32, hour: u32) {
        if self.day != day {
            // Where midnight is not on the hour, this one can hold yesterday's writes too.
            self.first = hour + u32::from(hour == self.last);
            self.day = day;
            // Later days stay: some PCs start with an old date until the clock is set.
            let oldest = *habit_days(day).start();
            self.days.retain_mut(|(_, days)| {
                days.retain(|d| *d >= oldest);
                !days.is_empty()
            });
        } else if hour + 1 < self.first {
            // The clock was ahead.
            self.first = hour;
        }
        self.last = hour;
    }

    /// Count today if enough was rewritten. The day of an alert does not count towards the next one.
    /// Returns whether that is new.
    fn count(&mut self, app: &AppKey, hours: &Hours, last_alert: u32) -> bool {
        let today: u64 = hours.range(self.first..).map(|(_, bytes)| bytes).sum();
        if last_alert >= self.first || today < HABIT_A_DAY {
            return false;
        }
        if let Some((_, days)) = self.days.iter_mut().find(|(a, _)| a == app) {
            return days.insert(self.day);
        }
        self.days.push((app.clone(), BTreeSet::from([self.day])));
        true
    }

    /// On how many of the last seven days, if that makes it a habit, or 0.
    fn of(&self, app: &AppKey) -> u32 {
        let days = self.days.iter().find(|(a, _)| a == app);
        days.map_or(0, |(_, days)| habit(days, self.day))
    }

    fn forget(&mut self, app: &AppKey) {
        self.days.retain(|(a, _)| a != app);
    }
}

/// What failed, and SQLite's number for why.
pub type Fault = (Code, Option<i32>);

pub struct Engine {
    store: Store,
    exclusions: Exclusions,
    defaults: Vec<AppKey>,
    index: Index,
    sensitivity: Sensitivity,
    window: Window,
    day: u32,
    unsaved: HashMap<AppKey, u64>,
    /// Where each program wrote today. In memory only.
    places: HashMap<AppKey, Places>,
    raised: HashMap<AppKey, Raised>,
    habits: Habits,
    /// What the user expected of a habit when they said so today.
    accepted: HashMap<AppKey, Expected>,
    /// Days that are not normal for an app, until that is saved.
    odd: Vec<(AppKey, u32)>,
    alerts: Vec<Alert>,
    next_id: u64,
    /// Programs with a listed problem that have written something, and the version they have now.
    listed: HashMap<AppKey, Option<String>>,
    /// Known problems the user was told of, and whether they have read about them.
    told: BTreeMap<String, bool>,
    /// The known problem each alert named when the user last got it. The list can change after that.
    shown: HashMap<u64, String>,
    /// The profile folder of the user alerts are shown to.
    profile: Option<String>,
    saves: u64,
    /// The last thing that failed, until the service records it.
    fault: Cell<Option<Fault>>,
}

impl Engine {
    pub fn new(store: Store, exclusions: Exclusions) -> Self {
        let mut engine = Self {
            store,
            defaults: exclusions.0.clone(),
            exclusions,
            index: Index::shipped(),
            sensitivity: Sensitivity::default(),
            window: Window::default(),
            day: 0,
            unsaved: HashMap::new(),
            places: HashMap::new(),
            raised: HashMap::new(),
            habits: Habits::default(),
            accepted: HashMap::new(),
            odd: Vec::new(),
            alerts: Vec::new(),
            next_id: 1,
            listed: HashMap::new(),
            told: BTreeMap::new(),
            shown: HashMap::new(),
            profile: None,
            saves: 0,
            fault: Cell::new(None),
        };
        engine.restore();
        engine
    }

    /// Take up what the last run kept: until someone signs in, no tray will send it again.
    fn restore(&mut self) {
        self.alerts = self.kept(ALERTS).unwrap_or_default();
        self.next_id = self.alerts.iter().map(|a| a.id + 1).max().unwrap_or(1);
        self.sensitivity = self.kept(SENSITIVITY).unwrap_or_default();
        if let Some((add, remove)) = self.kept::<(Vec<AppKey>, Vec<AppKey>)>(EXCLUSIONS) {
            self.exclude(&add, &remove);
        }
        if let Ok(Some(text)) = self.store.kept(INDEX) {
            self.index = parse_index(text.as_bytes()).unwrap_or_else(|_| Index::shipped());
        }
        if let Some(kept) = self.kept::<Kept>(REWRITING) {
            self.window.restore(kept);
        }
        self.window
            .set_expected(self.kept(EXPECTED_FILES).unwrap_or_default());
        let raised: Vec<(AppKey, Raised)> = self.kept(RAISED).unwrap_or_default();
        self.raised = raised.into_iter().collect();
        self.habits = self.kept(HABITS).unwrap_or_default();
        self.told = self.kept(TOLD).unwrap_or_default();
    }

    fn kept<T: serde::de::DeserializeOwned>(&self, name: &str) -> Option<T> {
        serde_json::from_str(&self.store.kept(name).ok()??).ok()
    }

    fn keep(&self, name: &str, value: &str) {
        if let Err(e) = self.store.keep(name, value) {
            self.fault.set(Some((Code::Save, error_number(&e))));
        }
    }

    /// The user's whole set of changes to the defaults.
    fn exclude(&mut self, add: &[AppKey], remove: &[AppKey]) {
        let kept = self.defaults.iter().filter(|a| !remove.contains(a));
        self.exclusions = Exclusions(kept.chain(add).cloned().collect());
    }

    pub fn take_fault(&mut self) -> Option<Fault> {
        self.fault.take()
    }

    pub fn saves(&self) -> u64 {
        self.saves
    }

    /// Start alert numbers somewhere new, so a restart does not reuse them.
    pub fn start_ids_at(&mut self, id: u64) {
        self.next_id = self.next_id.max(id);
    }

    pub fn set_profile(&mut self, profile: Option<String>) {
        self.profile = profile;
    }

    /// Some writes were not seen just now.
    pub fn lost_events(&mut self, hour: u32) {
        self.window.lost(hour);
    }

    /// The first hour whose writes still matter.
    pub fn since(&self) -> u32 {
        self.window.since()
    }

    /// Call about once a minute with what was written since. `hour` counts hours since 1970.
    /// Returns how many alerts were raised.
    pub fn tick(
        &mut self,
        day: u32,
        hour: u32,
        activity: Vec<Activity>,
        facts: &mut dyn FnMut(&AppKey) -> Facts,
    ) -> usize {
        if day != self.day {
            if self.day != 0 {
                self.alerts.retain(|a| a.day >= day.saturating_sub(KEEP_DAYS));
                self.save();
                if let Err(e) = self.store.prune(day) {
                    self.fault.set(Some((Code::Save, error_number(&e))));
                }
            }
            self.day = day;
            self.places.clear();
            self.accepted.clear();
            self.raised
                .retain(|_, r| r.volume == day || r.rewriting_lately(hour));
        }
        self.habits.start(day, hour);
        self.window.awake(hour);
        let mut active: Vec<AppKey> = Vec::new();
        for a in activity {
            *self.unsaved.entry(a.app.clone()).or_default() += a.written;
            for file in &a.rewritten {
                self.window.add(&a.app, file);
            }
            self.place(&a.app, a.places);
            active.push(a.app);
        }
        active.sort_by(|a, b| (&a.program, &a.publisher).cmp(&(&b.program, &b.publisher)));
        active.dedup();
        active
            .iter()
            .filter(|app| self.consider(app, hour, facts))
            .count()
    }

    fn place(&mut self, app: &AppKey, new: Places) {
        if new == Places::default() {
            return;
        }
        if self.places.len() >= MOST_PLACED && !self.places.contains_key(app) {
            let mut totals: Vec<u64> = self.places.values().map(Places::total).collect();
            let middle = *totals.select_nth_unstable(MOST_PLACED / 2).1;
            self.places.retain(|_, p| p.total() > middle);
        }
        self.places.entry(app.clone()).or_default().absorb(new);
    }

    /// Raise an alert if this program deserves one that it has not had lately.
    fn consider(&mut self, app: &AppKey, hour: u32, facts: &mut dyn FnMut(&AppKey) -> Facts) -> bool {
        let day = self.day;
        let raised = self.raised.get(app).copied().unwrap_or_default();
        let hours = self.window.rewritten(app);
        let mut rewrites = self.window.files(app);
        if self.habits.count(app, &hours, raised.rewriting) {
            // Some PCs are only ever switched off at the wall.
            self.save();
        }
        self.follow(app, &rewrites, &hours);
        let steady = is_rewriting(&hours, hour);
        let days = if steady { 0 } else { self.habits.of(app) };
        // Right after a restart the files are not known yet, and an alert has to name them.
        let rewriting = (steady || days > 0) && !raised.rewriting_lately(hour) && !rewrites.is_empty();
        let mut reason = None;
        if raised.volume != day {
            reason = self.reason(app, day);
        }
        if reason.is_none() && !rewriting {
            return false;
        }
        let today = self.total(app, day);
        let known = (|| {
            Ok((
                self.store.is_snoozed(app, day)?,
                self.store.is_expected(app, day, today)?,
                self.store.history(app, day)?,
                self.store.odd_days(app, *habit_days(day).start())?,
            ))
        })();
        let (snoozed, expected, history, mut odd) = match known {
            Ok(known) => known,
            Err(e) => {
                // Without the history there is nothing to judge against, or to say what was accepted.
                self.fault.set(Some((Code::History, error_number(&e))));
                return false;
            }
        };
        reason = reason.filter(|_| !expected);
        // Those not saved yet count too.
        odd.extend(self.odd.iter().filter(|(a, _)| a == app).map(|(_, day)| *day));
        if reason.is_some_and(|r| r != Reason::DailyCap)
            && !odd.iter().any(|d| *d < day && habit_days(day).contains(d))
        {
            // One unusual day may be a large job. A second within a week is worth a word.
            reason = None;
            if !odd.contains(&day) {
                self.odd.push((app.clone(), day));
                self.save();
            }
        }
        if reason.is_none() && (snoozed || !rewriting) {
            return false;
        }
        self.raised.insert(
            app.clone(),
            Raised {
                volume: if reason.is_some() { day } else { raised.volume },
                rewriting: if rewriting && !snoozed {
                    hour
                } else {
                    raised.rewriting
                },
            },
        );
        if !snoozed {
            if rewriting {
                self.habits.forget(app);
            } else {
                rewrites.retain(|r| r.written >= WORTH_NAMING);
            }
            rewrites.truncate(MAX_FILES);
            let facts = facts(app);
            let id = self.next_id;
            self.next_id += 1;
            let places = self.places.get(app).filter(|_| reason.is_some());
            let places = places.map(|p| p.top(MAX_PLACES)).unwrap_or_default();
            self.push_alert(Alert {
                id,
                app: app.clone(),
                today,
                typical: percentile(&history, 50).filter(|_| history.len() >= TYPICAL_AFTER),
                reason,
                rewrites,
                places,
                version: facts.version,
                drive_total: facts.drive_total,
                day,
                rewritten: hours.values().sum(),
                hours: hours.len() as u32,
                rewriting,
                days: if rewriting { days } else { 0 },
                at_least: self.window.is_partial(),
                known: Vec::new(),
                problem: None,
                a_day: None,
            });
        }
        // A snoozed day is no more normal than any other.
        if reason.is_some() {
            self.odd.push((app.clone(), day));
        }
        self.save();
        !snoozed
    }

    /// An alert about a habit is raised early in a burst. What it says, and what the user expects when
    /// they say so, is all of that burst.
    fn follow(&mut self, app: &AppKey, now: &[Rewrite], hours: &Hours) {
        if let Some(answered) = self.accepted.get(app) {
            self.window.settle(app, answered);
        }
        let waiting = self.alerts.iter_mut().find(|a| a.app == *app);
        let Some(alert) = waiting.filter(|a| a.days > 0 && a.day == self.day) else {
            return;
        };
        // After a restart the alert knows files that the window does not.
        for file in now.iter().take(MAX_FILES) {
            match alert.rewrites.iter_mut().find(|r| r.path == file.path) {
                Some(known) if known.written < file.written => *known = file.clone(),
                Some(_) => {}
                None => alert.rewrites.push(file.clone()),
            }
        }
        alert.rewrites.sort_by_key(|r| std::cmp::Reverse(r.written));
        alert.rewrites.truncate(MAX_FILES);
        let rewritten = hours.values().sum();
        if rewritten > alert.rewritten {
            (alert.rewritten, alert.hours) = (rewritten, hours.len() as u32);
        }
    }

    /// One alert waits per program. A new one takes over what the old one said that it does not.
    fn push_alert(&mut self, mut new: Alert) {
        if let Some(at) = self.alerts.iter().position(|a| a.app == new.app) {
            let old = self.alerts.remove(at);
            // Whichever figures are taken over may be too low.
            let mut taken = false;
            new.version = new.version.take().or(old.version);
            if new.reason.is_none() && old.reason.is_some() {
                new.reason = old.reason;
                new.places = old.places;
                taken = true;
                if old.day != new.day {
                    (new.day, new.today, new.typical) = (old.day, old.today, old.typical);
                }
            }
            if !new.rewriting && old.rewriting {
                new.rewriting = true;
                new.rewrites = old.rewrites;
                (new.rewritten, new.hours, new.days) = (old.rewritten, old.hours, old.days);
                taken = true;
            }
            if taken {
                new.at_least |= old.at_least;
            }
        }
        self.alerts.push(new);
        if self.alerts.len() > MAX_ALERTS {
            self.alerts.remove(0);
        }
    }

    /// Whether it matters which version of this program runs here.
    pub fn is_listed(&self, app: &AppKey) -> bool {
        self.index.is_listed(app)
    }

    /// A listed program that wrote something is still here, in this version.
    pub fn runs(&mut self, app: AppKey, version: Option<String>) {
        self.listed.insert(app, version);
    }

    pub fn is_gone(&mut self, app: &AppKey) {
        self.listed.remove(app);
    }

    /// Known problems the user has not read about yet. An alert says the same, so one that waits comes first.
    pub fn notices(&self) -> Vec<Notice> {
        let mut notices: Vec<Notice> = self
            .listed
            .iter()
            .filter(|(app, _)| !self.alerts.iter().any(|a| a.app == **app))
            .filter_map(|(app, version)| {
                let problem = self.index.problem(app, version.as_deref())?.clone();
                let told = self.told.get(&problem.id()).copied();
                (told != Some(true)).then(|| Notice {
                    problem,
                    version: version.clone(),
                    new: told.is_none(),
                })
            })
            .collect();
        notices.sort_by(|a, b| a.problem.name.cmp(&b.problem.name));
        notices
    }

    fn tell(&mut self, id: String, read: bool) {
        *self.told.entry(id).or_default() |= read;
        self.keep(TOLD, &serde_json::to_string(&self.told).unwrap_or_default());
    }

    /// The program closest to an alert about rewriting, if any is at least half way. One that has just
    /// had its alert, or is snoozed, is not on its way to one.
    pub fn nearest(&self) -> Option<Nearest> {
        let now = self.window.last();
        let mut on_their_way: Vec<(f64, &AppKey, Nearest)> = self
            .window
            .apps()
            .filter(|app| !self.raised.get(app).is_some_and(|r| r.rewriting_lately(now)))
            .filter_map(|app| {
                let hours = self.window.rewritten(app);
                let rewritten = hours.values().sum::<u64>();
                let busy = hours.values().filter(|h| **h >= IN_AN_HOUR).count();
                let part =
                    (rewritten as f64 / REWRITING_TOTAL as f64).min(busy as f64 / REWRITING_HOURS as f64);
                let nearest = Nearest {
                    program: app.program.clone(),
                    rewritten,
                    hours: busy as u32,
                };
                (part >= 0.5).then_some((part, app, nearest))
            })
            .collect();
        on_their_way.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.program.cmp(&b.1.program)));
        on_their_way
            .into_iter()
            .find(|(_, app, _)| !self.store.is_snoozed(app, self.day).unwrap_or(false))
            .map(|(_, _, nearest)| nearest)
    }

    /// An alert is raised early in the day it is about, so this looks at how that day went on. Hours of
    /// use can be spread over many days, and then a day has less rewriting than all of them together.
    fn a_day(&self, alert: &Alert) -> u64 {
        let that_day = self.total(&alert.app, alert.day).max(alert.today);
        // A habit is about one day, and the last 24 hours of use can hold the bursts of two.
        if !alert.rewriting || alert.days > 0 {
            return that_day;
        }
        let now: u64 = self.window.rewritten(&alert.app).values().sum();
        let hours = u64::from(self.window.span().max(24));
        that_day.max(alert.rewritten.max(now).saturating_mul(24) / hours)
    }

    /// Alerts as the tray's user may see them.
    fn visible_alerts(&self) -> Vec<Alert> {
        let mut alerts = self.alerts.clone();
        for alert in &mut alerts {
            alert.known = self.index.known(&alert.app, &alert.rewrites);
            let version = self.listed.get(&alert.app).and_then(|v| v.as_deref());
            alert.problem = self.index.problem(&alert.app, version).cloned();
            alert.a_day = Some(self.a_day(alert));
            for place in &mut alert.places {
                let hide = |path: &str| redact_other_users(path, self.profile.as_deref());
                // The file can be in folders further down, which are as private.
                let path = format!("{}{}", place.folder, place.file);
                if hide(&path) != path {
                    place.file = place.file.rsplit('\\').next().unwrap_or_default().into();
                }
                place.folder = hide(&place.folder);
            }
        }
        for rewrite in alerts.iter_mut().flat_map(|a| a.rewrites.iter_mut()) {
            rewrite.path = redact_other_users(&rewrite.path, self.profile.as_deref());
        }
        alerts
    }

    /// Whether everything was saved.
    pub fn save(&mut self) -> bool {
        self.save_with(|_| Ok(()))
    }

    /// Save together with one more change: both happen or neither does.
    fn save_with(&mut self, also: impl FnOnce(&Store) -> rusqlite::Result<()>) -> bool {
        let (day, unsaved, odd) = (self.day, &self.unsaved, &self.odd);
        let rewriting = serde_json::to_string(&self.window.keep()).unwrap_or_default();
        let expected = serde_json::to_string(&self.window.expected()).unwrap_or_default();
        let alerts = serde_json::to_string(&self.alerts).unwrap_or_default();
        let mut raised: Vec<_> = self.raised.iter().collect();
        raised.sort_by(|a, b| (&a.0.program, &a.0.publisher).cmp(&(&b.0.program, &b.0.publisher)));
        let raised = serde_json::to_string(&raised).unwrap_or_default();
        let habits = serde_json::to_string(&self.habits).unwrap_or_default();
        let saved = self.store.atomically(|store| {
            for (app, bytes) in unsaved {
                store.add_day(app, day, *bytes)?;
            }
            for (app, day) in odd {
                store.mark_odd(app, *day)?;
            }
            store.settle_expected()?;
            store.keep(ALERTS, &alerts)?;
            store.keep(REWRITING, &rewriting)?;
            store.keep(EXPECTED_FILES, &expected)?;
            store.keep(RAISED, &raised)?;
            store.keep(HABITS, &habits)?;
            also(store)
        });
        // Anything that fails to save stays in memory for next time.
        if let Err(e) = saved {
            self.fault.set(Some((Code::Save, error_number(&e))));
            return false;
        }
        self.unsaved.clear();
        self.odd.clear();
        self.saves += 1;
        true
    }

    pub fn handle(&mut self, request: Request, day: u32) -> Response {
        match request {
            Request::GetAlerts => {
                let alerts = self.visible_alerts();
                let named = alerts
                    .iter()
                    .filter_map(|a| Some((a.id, a.problem.as_ref()?.id())));
                self.shown = named.collect();
                Response::Alerts(alerts)
            }
            Request::Expected(id) => {
                let alert = self.alerts.iter().find(|a| a.id == id).cloned();
                let before = (self.window.clone(), self.raised.clone(), self.habits.clone());
                if let Some(raised) = alert.as_ref().and_then(|a| self.raised.get_mut(&a.app)) {
                    // What is expected has a limit, and passing it today is news again.
                    raised.volume = 0;
                }
                if let Some(a) = &alert {
                    self.habits.forget(&a.app);
                }
                if let Some(a) = alert.as_ref().filter(|a| !a.rewrites.is_empty()) {
                    self.window.expect(&a.app, &a.rewrites);
                }
                let answer = self.answer(id, |store, a| match a.reason {
                    Some(_) => store.set_expected(&a.app, a.day, a.today),
                    None => Ok(()),
                });
                if answer != Response::Ok {
                    (self.window, self.raised, self.habits) = before;
                } else if let Some(a) = alert.filter(|a| a.days > 0 && a.day == self.day) {
                    let expected = self.window.expected();
                    let of_app = expected.into_iter().find(|(app, _)| **app == a.app);
                    let answered = of_app.map(|(_, e)| e.clone()).unwrap_or_default();
                    self.accepted.insert(a.app, answered);
                }
                answer
            }
            Request::Snooze(id) => self.answer(id, |store, a| store.snooze(&a.app, day + 7)),
            Request::Dismiss(id) => self.answer(id, |_, _| Ok(())),
            Request::Told { id, read } => {
                // Only what is listed, so that nothing else can pile up.
                if self.index.problems.iter().any(|p| p.id() == id) {
                    self.tell(id, read);
                }
                Response::Ok
            }
            Request::ShareText(id) => Response::Text(self.share(id)),
            Request::DeleteHistory => {
                self.unsaved.clear();
                self.odd.clear();
                self.alerts.clear();
                self.window.clear();
                self.places.clear();
                self.raised.clear();
                self.habits.days.clear();
                self.accepted.clear();
                self.told.clear();
                match self.store.delete_all() {
                    Ok(()) => Response::Ok,
                    Err(e) => Response::Error(e.to_string()),
                }
            }
            Request::SetIndex(text) => match parse_index(text.as_bytes()) {
                Ok(index) => {
                    self.keep(INDEX, &text);
                    self.index = index;
                    Response::Ok
                }
                Err(e) => Response::Error(format!("{e:?}")),
            },
            Request::GetExclusions => Response::Apps(self.exclusions.0.clone()),
            Request::SetExclusions { add, remove } => {
                self.exclude(&add, &remove);
                let changes = serde_json::to_string(&(add, remove)).unwrap_or_default();
                self.keep(EXCLUSIONS, &changes);
                Response::Ok
            }
            Request::GetTop => self.top(day),
            Request::Update { .. } | Request::SilentUpdates | Request::GetStatus | Request::SetDebug(_) => {
                Response::Error("handled by the service".into())
            }
            Request::SetSensitivity(s) => {
                self.sensitivity = s;
                self.keep(SENSITIVITY, &serde_json::to_string(&s).unwrap_or_default());
                Response::Ok
            }
        }
    }

    fn answer(&mut self, id: u64, act: impl FnOnce(&Store, &Alert) -> rusqlite::Result<()>) -> Response {
        let Some(at) = self.alerts.iter().position(|a| a.id == id) else {
            return Response::Error("no such alert".into());
        };
        let alert = self.alerts.remove(at);
        if self.save_with(|store| act(store, &alert)) {
            // The alert said it, so there is no need to repeat it.
            if let Some(problem) = self.shown.remove(&id) {
                self.tell(problem, true);
            }
            return Response::Ok;
        }
        self.alerts.insert(at, alert);
        Response::Error("could not be saved".into())
    }

    fn total(&self, app: &AppKey, day: u32) -> u64 {
        let saved = self.store.day_total(app, day).unwrap_or(0);
        let unsaved = self.unsaved.get(app).filter(|_| day == self.day);
        saved.saturating_add(unsaved.copied().unwrap_or(0))
    }

    fn history(&self, app: &AppKey, before: u32) -> Option<Vec<u64>> {
        let history = self.store.history(app, before);
        if let Err(e) = &history {
            self.fault.set(Some((Code::History, error_number(e))));
        }
        history.ok()
    }

    fn reason(&self, app: &AppKey, day: u32) -> Option<Reason> {
        let history = self.history(app, day)?;
        let community = self.index.community(app);
        let excluded = self.exclusions.contains(app);
        judge(
            self.total(app, day),
            &history,
            community.as_ref(),
            excluded,
            self.sensitivity,
        )
    }

    /// The last seven days, or fewer if nothing was recorded before.
    fn top(&self, day: u32) -> Response {
        let since = day.saturating_sub(6);
        let first = self.store.first_day_since(since).unwrap_or_default();
        let mut totals: HashMap<AppKey, u64> = self
            .store
            .totals_since(since)
            .unwrap_or_default()
            .into_iter()
            .collect();
        for (app, bytes) in &self.unsaved {
            *totals.entry(app.clone()).or_default() += bytes;
        }
        let mut top: Vec<_> = totals.into_iter().collect();
        top.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.program.cmp(&b.0.program)));
        top.truncate(15);
        Response::Top {
            apps: top,
            days: day.saturating_sub(first.unwrap_or(day)) + 1,
        }
    }

    fn share(&self, id: u64) -> Option<String> {
        let alert = self.alerts.iter().find(|a| a.id == id)?;
        let publisher = alert.app.publisher.as_ref()?;
        let stem = alert.app.program.trim_end_matches(".exe").to_string();
        let allowed: Vec<String> = publisher
            .split_whitespace()
            .take(1)
            .map(str::to_string)
            .chain([stem])
            .collect();
        let mut days = self.store.history(&alert.app, alert.day).unwrap_or_default();
        days.push(alert.today);
        let mut locations: Vec<String> = alert
            .rewrites
            .iter()
            .map(|r| scrub_path(&r.path, &known_folders(&r.path), &allowed))
            .collect();
        locations.sort();
        locations.dedup();
        locations.truncate(10);
        let ratio = alert
            .rewrites
            .iter()
            .map(|r| r.written / r.size.max(1))
            .max()
            .unwrap_or(1);
        share_text(
            &alert.app,
            Signature {
                program: String::new(),
                publisher: String::new(),
                version: alert.version.clone().unwrap_or_default(),
                typical_day: percentile(&days, 50).unwrap_or(0),
                busy_day: percentile(&days, 95).unwrap_or(0),
                locations,
                rewrite_ratio: u32::try_from(ratio).unwrap_or(u32::MAX),
            },
        )
    }
}

fn percentile(days: &[u64], percent: usize) -> Option<u64> {
    let mut sorted = days.to_vec();
    sorted.sort_unstable();
    let last = sorted.len().checked_sub(1)?;
    Some(sorted[(last * percent).div_ceil(100).min(last)])
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1_000_000_000;
    const MB: u64 = 1_000_000;
    const FILE: &str = r"C:\ProgramData\Acme\x.json";

    fn app(name: &str) -> AppKey {
        AppKey {
            publisher: Some("Acme".into()),
            program: name.into(),
        }
    }
    fn wrote(name: &str, written: u64) -> Activity {
        Activity {
            app: app(name),
            written,
            rewritten: vec![],
            places: Places::default(),
        }
    }
    fn rewrote(hour: u32, path: &str, bytes: u64) -> Activity {
        Activity {
            app: app("a.exe"),
            written: bytes,
            rewritten: vec![Rewritten {
                path: path.into(),
                size: 1_000,
                bytes,
                hour,
            }],
            places: Places::default(),
        }
    }
    fn open(exclusions: Vec<AppKey>) -> Engine {
        Engine::new(
            Store::open(std::path::Path::new(":memory:")).unwrap(),
            Exclusions(exclusions),
        )
    }
    fn engine() -> Engine {
        open(vec![])
    }
    fn tick(e: &mut Engine, day: u32, hour: u32, activity: Vec<Activity>) -> usize {
        e.tick(day, hour, activity, &mut |_| Facts {
            version: Some("1.2".into()),
            drive_total: Some(7_000 * GB),
        })
    }
    /// Write this much on this day.
    fn spike(e: &mut Engine, day: u32, bytes: u64) -> usize {
        tick(e, day, day * 24, vec![wrote("a.exe", bytes)])
    }
    /// Rewrite this much in this hour.
    fn rewrite_in(e: &mut Engine, hour: u32, path: &str, bytes: u64) -> usize {
        tick(e, hour / 24, hour, vec![rewrote(hour, path, bytes)])
    }
    /// Rewrite steadily for six hours of this day.
    fn rewrite(e: &mut Engine, day: u32, path: &str) -> usize {
        (0..6).map(|n| rewrite_in(e, day * 24 + n, path, 400 * MB)).sum()
    }
    fn alerts(e: &mut Engine) -> Vec<Alert> {
        match e.handle(Request::GetAlerts, 10) {
            Response::Alerts(a) => a,
            other => panic!("{other:?}"),
        }
    }
    fn answer(e: &mut Engine, request: fn(u64) -> Request, day: u32) {
        let id = alerts(e)[0].id;
        assert_eq!(e.handle(request(id), day), Response::Ok);
        assert!(alerts(e).is_empty());
    }

    #[test]
    fn a_large_total_is_reported_at_once_and_once_a_day() {
        let mut e = engine();
        assert_eq!(spike(&mut e, 10, 60 * GB), 1);
        assert_eq!(spike(&mut e, 10, 60 * GB), 0);
        let a = alerts(&mut e);
        assert_eq!((a.len(), a[0].today, a[0].hours), (1, 60 * GB, 0));
        assert_eq!((a[0].reason, a[0].rewriting), (Some(Reason::DailyCap), false));
        assert_eq!(a[0].drive_total, Some(7_000 * GB));
        assert_eq!(spike(&mut e, 11, 60 * GB), 1);
        assert_eq!(alerts(&mut e).len(), 1, "one waiting alert per program");
    }
    #[test]
    fn steady_rewriting_is_reported_after_six_hours_with_its_files() {
        let mut e = engine();
        for n in 0..5 {
            assert_eq!(rewrite_in(&mut e, 240 + n, FILE, 400 * MB), 0);
        }
        assert_eq!(rewrite_in(&mut e, 245, FILE, 400 * MB), 1);
        let a = &alerts(&mut e)[0];
        assert_eq!((a.reason, a.rewriting, a.at_least), (None, true, false));
        assert_eq!((a.rewritten, a.hours), (2_400 * MB, 6));
        assert_eq!((a.rewrites.len(), a.rewrites[0].path.as_str()), (1, FILE));
    }
    /// The PC is on from 8 to 20 and nothing is rewritten.
    fn use_all_day(e: &mut Engine, day: u32) {
        for minute in 0..12 * 10 {
            tick(e, day, day * 24 + 8 + minute / 10, vec![]);
        }
    }
    /// One burst in one hour of each of these days, dismissing any alert. Returns the days with one.
    fn bursts(e: &mut Engine, days: impl IntoIterator<Item = u32>, bytes: u64) -> Vec<u32> {
        let mut raised = Vec::new();
        for day in days {
            use_all_day(e, day);
            for _ in 0..4 {
                if rewrite_in(e, day * 24 + 20, FILE, bytes / 4) > 0 {
                    raised.push(day);
                    answer(e, Request::Dismiss, day);
                }
            }
        }
        raised
    }
    #[test]
    fn a_burst_every_day_is_reported_on_the_fifth_and_then_starts_over() {
        let mut e = engine();
        assert_eq!(bursts(&mut e, 10..25, 24 * GB), [14, 19, 24]);
    }
    #[test]
    fn a_burst_now_and_then_is_not_reported() {
        let mut e = engine();
        assert!(bursts(&mut e, [10, 13, 15, 17, 20, 22, 24, 27], 24 * GB).is_empty());
        assert!(
            bursts(&mut e, 40..60, HABIT_A_DAY - MB).is_empty(),
            "too little a day"
        );
    }
    #[test]
    fn an_alert_about_a_habit_says_on_how_many_days() {
        let mut e = engine();
        bursts(&mut e, 10..14, 24 * GB);
        assert_eq!(rewrite_in(&mut e, 14 * 24 + 20, FILE, 24 * GB), 1);
        let a = &alerts(&mut e)[0];
        assert_eq!((a.reason, a.rewriting, a.days), (None, true, 5));
        assert_eq!(a.rewrites[0].path, FILE);
        // The volume alert that follows does not lose it.
        spike(&mut e, 14, 60 * GB);
        let a = &alerts(&mut e)[0];
        assert_eq!((a.reason, a.days), (Some(Reason::DailyCap), 5));
    }
    #[test]
    fn a_habit_is_judged_by_one_day_even_with_two_bursts_in_24_hours() {
        let mut e = engine();
        bursts(&mut e, 10..14, 24 * GB);
        assert_eq!(rewrite_in(&mut e, 14 * 24 + 15, FILE, 24 * GB), 1);
        let a = &alerts(&mut e)[0];
        assert!(a.rewritten >= 48 * GB, "{}", a.rewritten);
        assert_eq!(a.a_day, Some(24 * GB));
    }
    #[test]
    fn a_day_right_after_an_alert_counts_and_the_day_of_the_alert_does_not() {
        let mut e = engine();
        bursts(&mut e, 10..14, 24 * GB);
        assert_eq!(rewrite_in(&mut e, 14 * 24 + 23, FILE, 6 * GB), 1);
        assert_eq!(rewrite_in(&mut e, 14 * 24 + 23, FILE, 6 * GB), 0);
        // Half an hour after midnight, and nothing else that day.
        assert_eq!(rewrite_in(&mut e, 15 * 24, FILE, 6 * GB), 0);
        assert_eq!(bursts(&mut e, 16..20, 6 * GB), [19]);
    }
    #[test]
    fn hours_of_use_spread_over_days_do_not_count_twice() {
        // One burst, and then so little use that it stays in the last 24 hours for days.
        let mut e = engine();
        rewrite_in(&mut e, 260, FILE, 24 * GB);
        for day in 11..15 {
            assert_eq!(rewrite_in(&mut e, day * 24 + 20, FILE, 100 * MB), 0, "{day}");
        }
    }
    #[test]
    fn a_habit_is_remembered_across_restarts_without_file_names() {
        let disk = Restartable::new("habit");
        for day in 10..14 {
            // Each day's burst has a restart in the middle.
            for _ in 0..2 {
                let mut e = disk.start();
                assert_eq!(rewrite_in(&mut e, day * 24 + 20, FILE, HABIT_A_DAY / 2), 0);
                e.save();
            }
        }
        let file = std::fs::read(&disk.0).unwrap();
        assert!(!file.windows(6).any(|w| w == b"x.json"));
        assert_eq!(bursts(&mut disk.start(), [14], HABIT_A_DAY), [14]);
    }
    #[test]
    fn an_expected_or_snoozed_habit_stays_quiet() {
        let mut e = engine();
        bursts(&mut e, 10..14, 24 * GB);
        rewrite_in(&mut e, 14 * 24 + 20, FILE, 24 * GB);
        answer(&mut e, Request::Snooze, 14);
        assert_eq!(bursts(&mut e, 15..22, 24 * GB), [21], "a week later");
        bursts(&mut e, 22..26, 24 * GB);
        rewrite_in(&mut e, 26 * 24 + 20, FILE, 24 * GB);
        answer(&mut e, Request::Expected, 26);
        assert!(bursts(&mut e, 27..40, 24 * GB).is_empty());
    }
    #[test]
    fn deleting_history_forgets_a_habit() {
        let mut e = engine();
        bursts(&mut e, 10..14, 24 * GB);
        e.handle(Request::DeleteHistory, 14);
        assert!(bursts(&mut e, 14..18, 24 * GB).is_empty());
    }
    #[test]
    fn a_day_with_a_burst_is_saved_at_once_and_only_once() {
        // The PC always loses power, so nothing else is ever saved.
        let disk = Restartable::new("power");
        let mut raised = Vec::new();
        for day in 10..20 {
            raised.extend(bursts(&mut disk.start(), [day], 24 * GB));
        }
        assert_eq!(raised, [14, 19]);
        let mut e = engine();
        use_all_day(&mut e, 10);
        let before = e.saves();
        for _ in 0..50 {
            rewrite_in(&mut e, 260, FILE, GB);
        }
        assert_eq!(e.saves(), before + 1);
    }
    #[test]
    fn a_burst_counts_even_if_little_is_written_in_its_last_hour() {
        let mut e = engine();
        let raised = (10..15).map(|day| {
            use_all_day(&mut e, day);
            rewrite_in(&mut e, day * 24 + 20, FILE, HABIT_A_DAY - 20 * MB)
                + rewrite_in(&mut e, day * 24 + 21, FILE, 40 * MB)
        });
        assert_eq!(raised.sum::<usize>(), 1);
    }
    #[test]
    fn a_habit_called_expected_at_once_or_the_next_morning_stays_quiet() {
        for next_morning in [false, true] {
            let disk = Restartable::new("early-answer");
            let mut e = disk.start();
            bursts(&mut e, 10..14, 24 * GB);
            // This PC is always on, so the last 24 hours have nothing of the day before.
            for tick_ in 0..24 * 10 {
                let hour = 13 * 24 + 21 + tick_ / 10;
                tick(&mut e, hour / 24, hour, vec![]);
            }
            assert_eq!(rewrite_in(&mut e, 14 * 24 + 20, FILE, HABIT_A_DAY), 1);
            if !next_morning {
                answer(&mut e, Request::Expected, 14);
            }
            for _ in 0..10 {
                assert_eq!(rewrite_in(&mut e, 14 * 24 + 20, FILE, 2 * GB), 0);
            }
            if next_morning {
                assert_eq!(alerts(&mut e)[0].rewrites[0].written, 25 * GB, "it went on");
                e.save();
                drop(e);
                e = disk.start();
                tick(&mut e, 15, 15 * 24 + 8, vec![]);
                answer(&mut e, Request::Expected, 15);
            }
            assert!(bursts(&mut e, 15..40, 24 * GB).is_empty(), "{next_morning}");
        }
    }
    #[test]
    fn a_waiting_habit_alert_does_not_lose_files_to_a_restart() {
        let disk = Restartable::new("habit-files");
        let mut e = disk.start();
        bursts(&mut e, 10..14, 24 * GB);
        rewrite_in(&mut e, 14 * 24 + 20, FILE, 24 * GB);
        drop(e);
        let mut e = disk.start();
        rewrite_in(&mut e, 14 * 24 + 20, "other", 90 * GB);
        let a = alerts(&mut e).remove(0);
        let files: Vec<_> = a.rewrites.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(files, ["other", FILE], "both are what Expected is about");
    }
    #[test]
    fn a_habit_called_expected_is_heard_again_when_it_runs_away_the_same_day() {
        let mut e = engine();
        bursts(&mut e, 10..14, 24 * GB);
        use_all_day(&mut e, 14);
        assert_eq!(rewrite_in(&mut e, 14 * 24 + 20, FILE, 24 * GB), 1);
        answer(&mut e, Request::Expected, 14);
        for _ in 0..100 {
            rewrite_in(&mut e, 14 * 24 + 20, FILE, 20 * GB);
        }
        assert!(e.window.rewritten(&app("a.exe")).values().sum::<u64>() > 1_000 * GB);
    }
    #[test]
    fn expected_starts_the_count_of_days_again() {
        let mut e = engine();
        bursts(&mut e, 10..13, 24 * GB);
        spike(&mut e, 13, 60 * GB);
        answer(&mut e, Request::Expected, 13);
        assert!(bursts(&mut e, 13..17, 24 * GB).is_empty());
    }
    #[test]
    fn midnight_inside_an_hour_does_not_make_two_days_of_one_burst() {
        // India: the last half hour of one day and the first of the next are the same hour since 1970.
        let mut e = engine();
        for day in [10, 12, 14] {
            use_all_day(&mut e, day);
            let last = (day + 1) * 24;
            tick(&mut e, day, last, vec![rewrote(last, FILE, 24 * GB)]);
            for _ in 0..3 {
                let little = vec![rewrote(last, FILE, 60 * MB)];
                assert_eq!(tick(&mut e, day + 1, last, little), 0, "{day}");
            }
        }
    }
    #[test]
    fn a_clock_that_starts_wrong_does_not_hide_a_habit() {
        let mut e = engine();
        let mut raised = Vec::new();
        for day in 10..16 {
            // First years behind, then four hours ahead, then right.
            tick(&mut e, 3, 3 * 24, vec![]);
            tick(&mut e, day, day * 24 + 23, vec![]);
            raised.extend(bursts(&mut e, [day], 24 * GB));
        }
        assert_eq!(raised, [14]);
    }
    #[test]
    fn days_more_than_a_week_ago_are_not_counted() {
        let mut e = engine();
        for day in [3, 4, 5, 10, 11, 12, 13] {
            assert!(bursts(&mut e, [day], 24 * GB).is_empty());
        }
        rewrite_in(&mut e, 14 * 24 + 20, FILE, 24 * GB);
        assert_eq!(alerts(&mut e)[0].days, 5);
    }
    #[test]
    fn an_alert_about_steady_rewriting_is_not_about_a_habit() {
        let mut e = engine();
        bursts(&mut e, 10..14, 24 * GB);
        for n in 0..6 {
            rewrite_in(&mut e, 14 * 24 + 8 + n, FILE, 700 * MB);
        }
        assert_eq!(alerts(&mut e)[0].days, 0);
        answer(&mut e, Request::Dismiss, 14);
        (15..17).for_each(|day| use_all_day(&mut e, day));
        assert_eq!(bursts(&mut e, 17..23, 24 * GB), [21], "the days start again");
    }
    #[test]
    fn a_slow_rewriter_like_the_first_one_found_is_caught_within_a_day() {
        // Intel's program: about 88 MB every ten minutes, in short evenings of four hours.
        let mut e = engine();
        let mut raised = 0;
        for day in 10..12 {
            for tick_ in 0..24 {
                raised += rewrite_in(&mut e, day * 24 + 18 + tick_ / 6, FILE, 88 * MB);
            }
        }
        assert_eq!(raised, 1);
    }
    #[test]
    fn rewriting_never_becomes_normal() {
        let mut e = engine();
        for day in 10..40 {
            assert_eq!(rewrite(&mut e, day, FILE), 1, "day {day}");
            answer(&mut e, Request::Dismiss, day);
        }
    }
    #[test]
    fn rewriting_that_starts_after_a_volume_alert_is_reported_too() {
        let mut e = engine();
        spike(&mut e, 10, 60 * GB);
        assert_eq!(rewrite(&mut e, 10, FILE), 1);
        let a = alerts(&mut e);
        assert_eq!(
            (a.len(), a[0].reason, a[0].rewriting),
            (1, Some(Reason::DailyCap), true)
        );
        assert_eq!(a[0].today, 62_400 * MB, "the total is of now");
    }
    #[test]
    fn rewriting_that_stopped_is_not_reported_again() {
        let mut e = engine();
        for day in 10..12 {
            rewrite(&mut e, day, FILE);
        }
        answer(&mut e, Request::Dismiss, 11);
        for hour in 12 * 24..20 * 24 {
            let little = tick(&mut e, hour / 24, hour, vec![rewrote(hour, FILE, 1_000)]);
            assert_eq!(little, 0, "{hour}");
        }
    }
    #[test]
    fn the_program_nearest_to_an_alert_is_known_until_it_has_had_one() {
        let mut e = engine();
        let near = |e: &Engine| e.nearest().map(|n| (n.program, n.rewritten, n.hours));
        assert_eq!(near(&e), None);
        // Under half way is what ordinary programs do on many days.
        for n in 0..2 {
            rewrite_in(&mut e, 240 + n, FILE, 400 * MB);
        }
        assert_eq!(near(&e), None);
        rewrite_in(&mut e, 242, FILE, 400 * MB);
        assert_eq!(near(&e), Some(("a.exe".into(), 1_200 * MB, 3)));
        for n in 3..6 {
            rewrite_in(&mut e, 240 + n, FILE, 400 * MB);
        }
        assert_eq!(alerts(&mut e).len(), 1);
        assert_eq!(near(&e), None);
    }
    #[test]
    fn a_snoozed_program_is_not_on_its_way_to_an_alert() {
        let mut e = engine();
        rewrite(&mut e, 10, FILE);
        let id = alerts(&mut e)[0].id;
        e.handle(Request::Snooze(id), 10);
        // A day later it would count again, but not while it is snoozed.
        rewrite(&mut e, 11, FILE);
        rewrite(&mut e, 12, FILE);
        assert_eq!(e.nearest(), None);
    }
    #[test]
    fn an_alert_about_a_known_file_explains_it_and_a_new_list_replaces_the_words() {
        let mut e = engine();
        rewrite(&mut e, 10, FILE);
        assert!(alerts(&mut e)[0].known.is_empty());
        let list = r#"{"entries":[],"explained":[{"publisher":"Acme","program":"a.exe","files":["x.json"],
            "what":"Its log.","avoidable":true,"link":"https://github.com/ALEX8642/wearwarden/blob/main/docs/x.md"}]}"#;
        assert_eq!(e.handle(Request::SetIndex(list.into()), 10), Response::Ok);
        assert_eq!(alerts(&mut e)[0].known[0].what, "Its log.");
        e.handle(Request::SetIndex(r#"{"entries":[]}"#.into()), 10);
        assert!(alerts(&mut e)[0].known.is_empty());
    }
    #[test]
    fn midnight_does_not_repeat_an_alert() {
        let mut e = engine();
        let raised: usize = (258..270)
            .map(|hour| rewrite_in(&mut e, hour, FILE, 400 * MB))
            .sum();
        assert_eq!(raised, 1);
    }
    #[test]
    fn a_dismissed_alert_is_not_repeated_by_a_restart() {
        let disk = Restartable::new("dismissed");
        let mut e = disk.start();
        spike(&mut e, 10, 60 * GB);
        rewrite(&mut e, 10, FILE);
        answer(&mut e, Request::Dismiss, 10);
        drop(e);
        let mut e = disk.start();
        assert_eq!(spike(&mut e, 10, 1), 0);
        assert_eq!(rewrite_in(&mut e, 246, FILE, 400 * MB), 0);
    }
    #[test]
    fn after_a_restart_an_alert_waits_until_it_can_name_files() {
        let disk = Restartable::new("nameless");
        let mut e = disk.start();
        rewrite(&mut e, 10, FILE);
        drop(e);
        let mut e = disk.start();
        let before = alerts(&mut e);
        assert_eq!(spike(&mut e, 11, 1_000), 0);
        assert_eq!(alerts(&mut e), before);
        let other = r"C:\Acme\other.db";
        assert_eq!(rewrite_in(&mut e, 266, other, 40 * MB), 0);
        assert_eq!(rewrite_in(&mut e, 266, other, 10 * MB), 1);
        assert_eq!(alerts(&mut e)[0].rewrites[0].path, other);
    }
    #[test]
    fn no_alert_without_files_when_a_snooze_ends_right_after_a_restart() {
        let disk = Restartable::new("snoozed");
        let mut e = disk.start();
        rewrite(&mut e, 10, FILE);
        answer(&mut e, Request::Snooze, 10);
        for hour in 400..408 {
            rewrite_in(&mut e, hour, FILE, 400 * MB);
        }
        e.save();
        drop(e);
        let mut e = disk.start();
        assert_eq!(tick(&mut e, 17, 407, vec![wrote("a.exe", MB)]), 0);
        let more = rewrote(407, FILE, MB);
        assert_eq!(tick(&mut e, 17, 407, vec![more]), 1);
    }
    #[test]
    fn a_volume_alert_keeps_what_a_waiting_one_said_about_files() {
        let disk = Restartable::new("takeover");
        let mut e = disk.start();
        rewrite(&mut e, 10, FILE);
        drop(e);
        let mut e = disk.start();
        assert_eq!(spike(&mut e, 11, 60 * GB), 1);
        let a = &alerts(&mut e)[0];
        assert_eq!((a.day, a.today, a.rewriting), (11, 60 * GB, true));
        assert_eq!((a.rewrites[0].path.as_str(), a.rewritten), (FILE, 2_400 * MB));
    }
    #[test]
    fn a_rewriting_alert_keeps_the_day_of_a_waiting_volume_alert() {
        let mut e = engine();
        spike(&mut e, 10, 60 * GB);
        rewrite(&mut e, 11, FILE);
        let a = &alerts(&mut e)[0];
        assert_eq!((a.day, a.today, a.rewriting), (10, 60 * GB, true));
        assert_eq!(a.reason, Some(Reason::DailyCap));
    }
    #[test]
    fn a_figure_taken_over_is_still_a_minimum() {
        let mut e = engine();
        e.lost_events(240);
        spike(&mut e, 10, 60 * GB);
        for hour in 264..294 {
            rewrite_in(&mut e, hour, FILE, 400 * MB);
        }
        let a = &alerts(&mut e)[0];
        assert_eq!((a.today, a.rewriting, a.at_least), (60 * GB, true, true));
    }
    #[test]
    fn snoozed_days_do_not_become_normal() {
        let mut e = engine();
        for day in 1..=7 {
            spike(&mut e, day, GB / 10);
        }
        let mut raised = Vec::new();
        for day in 8..40 {
            if spike(&mut e, day, 5 * GB) > 0 {
                raised.push(day);
                answer(&mut e, Request::Snooze, day);
            }
        }
        assert_eq!(raised, [9, 16, 23, 30, 37]);
    }
    #[test]
    fn expected_said_after_midnight_is_about_the_day_of_the_alert() {
        let mut e = engine();
        spike(&mut e, 10, 60 * GB);
        spike(&mut e, 10, 20 * GB);
        spike(&mut e, 11, GB);
        answer(&mut e, Request::Expected, 11);
        assert_eq!(
            spike(&mut e, 12, 230 * GB),
            0,
            "three times all 80 GB of that day"
        );
    }
    #[test]
    fn expected_volume_is_heard_again_at_three_times_on_the_same_day() {
        let mut e = engine();
        spike(&mut e, 10, 60 * GB);
        answer(&mut e, Request::Expected, 10);
        assert_eq!(spike(&mut e, 10, 119 * GB), 0);
        assert_eq!(spike(&mut e, 10, GB), 1);
        assert_eq!(spike(&mut e, 10, GB), 0);
    }
    #[test]
    fn a_day_whose_alert_could_not_be_saved_still_does_not_become_normal() {
        let disk = Restartable::new("odd");
        let mut e = disk.start();
        let sql = |text: &str| {
            rusqlite::Connection::open(&disk.0)
                .unwrap()
                .execute_batch(text)
                .unwrap();
        };
        sql("ALTER TABLE odd RENAME TO away");
        // Reading the history needs the table too, so only the saving fails.
        sql("CREATE VIEW odd AS SELECT * FROM away");
        assert_eq!(spike(&mut e, 10, 60 * GB), 1);
        assert_eq!(e.take_fault(), Some((Code::Save, Some(1))));
        sql("DROP VIEW odd; ALTER TABLE away RENAME TO odd");
        assert!(e.save());
        assert_eq!(e.history(&app("a.exe"), 11), Some(vec![]));
    }
    #[test]
    fn a_volume_alert_names_only_files_rewritten_a_lot() {
        let mut e = engine();
        rewrite_in(&mut e, 240, "little", 99 * MB);
        rewrite_in(&mut e, 240, "much", 100 * MB);
        spike(&mut e, 10, 60 * GB);
        let a = &alerts(&mut e)[0];
        assert_eq!((a.rewrites.len(), a.rewrites[0].path.as_str()), (1, "much"));
    }
    #[test]
    fn many_files_with_random_names_stay_expected() {
        let mut e = engine();
        let mut raised = 0;
        for hour in 0..96u32 {
            let files = (0..100u32)
                .map(|n| {
                    let name = format!(r"C:\Acme\{:x}.tmp", (hour * 100 + n).wrapping_mul(2_654_435_761));
                    rewrote(240 + hour, &name, 4 * MB)
                })
                .collect();
            if tick(&mut e, 10 + hour / 24, 240 + hour, files) > 0 {
                raised += 1;
                answer(&mut e, Request::Expected, 10 + hour / 24);
            }
        }
        assert_eq!(raised, 1);
    }
    #[test]
    fn lost_events_make_the_figures_minimums() {
        let mut e = engine();
        e.lost_events(239);
        rewrite(&mut e, 10, FILE);
        assert!(alerts(&mut e)[0].at_least);
    }
    #[test]
    fn unreadable_history_is_a_fault_not_a_new_program() {
        let disk = Restartable::new("broken");
        let mut e = disk.start();
        disk.break_table("writes");
        assert_eq!(spike(&mut e, 10, 60 * GB), 0);
        assert_eq!(e.take_fault(), Some((Code::History, Some(1))));
        assert_eq!(rewrite(&mut e, 10, FILE), 0);
        assert_eq!(e.take_fault(), Some((Code::History, Some(1))));
        assert!(alerts(&mut e).is_empty());
        e.save();
        assert_eq!(e.take_fault(), Some((Code::Save, Some(1))));
        assert_eq!(e.take_fault(), None);
    }
    /// Write this much to a file.
    fn wrote_to(path: &str, bytes: u64) -> Activity {
        let mut a = wrote("a.exe", bytes);
        a.places.add(path, bytes);
        a
    }
    fn folders(e: &mut Engine) -> Vec<String> {
        let places = alerts(e).remove(0).places.into_iter();
        places.map(|p| format!("{}{}", p.folder, p.file)).collect()
    }
    #[test]
    fn an_alert_about_how_much_says_where_it_went_today() {
        let mut e = engine();
        tick(&mut e, 9, 9 * 24, vec![wrote_to(r"C:\Yesterday\x", 40 * GB)]);
        tick(&mut e, 10, 240, vec![wrote_to(r"C:\Acme\big.db", 40 * GB)]);
        let other = wrote_to(r"C:\Users\bob\App\x.tmp", 20 * GB);
        assert_eq!(tick(&mut e, 10, 240, vec![other]), 1);
        assert_eq!(
            folders(&mut e),
            [r"C:\Acme\big.db", r"C:\Users\(another user)\x.tmp"]
        );
        // An alert about rewriting takes the place of this one, and keeps what it said.
        assert_eq!(rewrite(&mut e, 10, FILE), 1);
        assert_eq!(folders(&mut e).len(), 2);
    }
    #[test]
    fn folders_of_other_users_stay_hidden_when_counted_together() {
        let mut e = engine();
        e.set_profile(Some(r"C:\Users\me".into()));
        let files = (0..20).map(|n| wrote_to(&format!(r"C:\Users\user{n}\Secret\x.db"), 3 * GB));
        assert_eq!(tick(&mut e, 10, 240, files.collect()), 1);
        assert_eq!(folders(&mut e), [r"C:\Users\x.db"]);
    }
    #[test]
    fn an_alert_about_rewriting_alone_names_files_and_not_folders() {
        let mut e = engine();
        tick(&mut e, 10, 240, vec![wrote_to(r"C:\Acme\big.db", GB)]);
        assert_eq!(rewrite(&mut e, 10, FILE), 1);
        assert!(alerts(&mut e)[0].places.is_empty());
    }
    #[test]
    fn many_programs_do_not_fill_memory_or_hide_the_worst() {
        let mut e = engine();
        for n in 0..2_000 {
            let mut small = wrote_to(r"C:\s", MB);
            small.app = app(&format!("{n}.exe"));
            tick(&mut e, 10, 240, vec![small, wrote_to(r"C:\Acme\big.db", 20 * MB)]);
            assert!(e.places.len() <= MOST_PLACED);
        }
        spike(&mut e, 10, 20 * GB);
        assert_eq!(folders(&mut e), [r"C:\Acme\big.db"]);
    }
    #[test]
    fn an_alert_stays_when_its_answer_cannot_be_saved() {
        for (table, request) in [
            ("expected", Request::Expected as fn(u64) -> Request),
            ("snoozed", Request::Snooze),
            ("kept", Request::Dismiss),
        ] {
            let disk = Restartable::new("unanswered");
            let mut e = disk.start();
            spike(&mut e, 10, 60 * GB);
            rewrite(&mut e, 10, FILE);
            disk.break_table(table);
            let id = alerts(&mut e)[0].id;
            assert!(matches!(e.handle(request(id), 10), Response::Error(_)), "{table}");
            assert_eq!(alerts(&mut e).len(), 1);
            assert!(
                !e.window.rewritten(&app("a.exe")).is_empty(),
                "nothing is half done"
            );
        }
    }
    #[test]
    fn expected_volume_covers_the_rest_of_the_day_but_not_rewriting() {
        let mut e = engine();
        spike(&mut e, 10, 60 * GB);
        answer(&mut e, Request::Expected, 10);
        spike(&mut e, 10, 40 * GB);
        assert_eq!(spike(&mut e, 11, 290 * GB), 0);
        assert_eq!(spike(&mut e, 12, 301 * GB), 1);
        answer(&mut e, Request::Dismiss, 12);
        assert_eq!(rewrite(&mut e, 13, FILE), 1);
    }
    #[test]
    fn expected_rewriting_stays_quiet_until_other_files_are_rewritten() {
        let mut e = engine();
        rewrite(&mut e, 10, r"C:\Acme\w-11.db");
        answer(&mut e, Request::Expected, 10);
        for day in 11..14 {
            for hour in 0..24 {
                assert_eq!(
                    rewrite_in(&mut e, day * 24 + hour, r"C:\Acme\w-12.db", 500 * MB),
                    0
                );
            }
        }
        assert_eq!(rewrite(&mut e, 14, r"C:\Acme\cache.db"), 1);
        assert_eq!(alerts(&mut e)[0].rewrites.len(), 1);
    }
    #[test]
    fn snoozing_quiets_a_program_for_a_week() {
        let mut e = engine();
        rewrite(&mut e, 10, FILE);
        answer(&mut e, Request::Snooze, 10);
        assert_eq!(rewrite(&mut e, 16, FILE), 0);
        assert_eq!(rewrite(&mut e, 17, FILE), 1);
    }
    #[test]
    fn excluded_programs_are_only_reported_for_rewriting() {
        let mut e = open(vec![app("a.exe")]);
        assert_eq!(spike(&mut e, 10, 80 * GB), 0);
        assert_eq!(rewrite(&mut e, 10, FILE), 1);
        assert_eq!(alerts(&mut e)[0].reason, None);
    }
    fn list(fixed: &str) -> Request {
        Request::SetIndex(format!(
            r#"{{"entries":[],"problems":[{{"name":"Acme A","publisher":"Acme","program":"a.exe",
            "measured":"1",{fixed}"what":"Its log.",
            "link":"https://github.com/ALEX8642/wearwarden/blob/main/docs/x.md"}}]}}"#
        ))
    }

    #[test]
    fn a_known_problem_is_told_once_and_again_when_it_is_solved() {
        let mut e = open(vec![]);
        e.handle(list(""), 10);
        assert!(e.notices().is_empty(), "it does not run here");
        assert!(e.is_listed(&app("a.exe")) && !e.is_listed(&app("b.exe")));
        e.runs(app("a.exe"), Some("1.5.0.0".into()));
        let first = e.notices().remove(0);
        assert!(first.new);
        let told = |read| Request::Told {
            id: first.problem.id(),
            read,
        };
        e.handle(told(false), 10);
        assert!(!e.notices()[0].new, "still there to read");
        e.handle(told(true), 10);
        assert!(e.notices().is_empty());

        e.handle(list(r#""fixed_in":"1.6","#), 10);
        let solved = e.notices().remove(0);
        assert!(solved.new && solved.problem.fixed_in.as_deref() == Some("1.6"));
        e.runs(app("a.exe"), Some("1.6.0.0".into()));
        assert!(e.notices().is_empty(), "updated");
        e.runs(app("a.exe"), Some("1.5.0.0".into()));
        assert_eq!(e.notices().len(), 1);
        e.is_gone(&app("a.exe"));
        assert!(e.notices().is_empty(), "removed");
    }
    #[test]
    fn what_was_told_outlives_a_restart_but_not_the_history() {
        let disk = Restartable::new("told");
        let start = || {
            let mut e = disk.start();
            e.handle(list(""), 10);
            e.runs(app("a.exe"), None);
            e
        };
        let mut e = start();
        let id = e.notices()[0].problem.id();
        e.handle(Request::Told { id, read: true }, 10);
        drop(e);
        let mut e = start();
        assert!(e.notices().is_empty());
        e.handle(Request::DeleteHistory, 10);
        assert_eq!(e.notices().len(), 1);
    }
    #[test]
    fn an_alert_takes_the_place_of_a_notice_and_names_the_fix() {
        let mut e = open(vec![]);
        e.handle(list(r#""fixed_in":"2.0","#), 10);
        e.runs(app("a.exe"), Some("1.0.0.0".into()));
        e.tick(10, 240, vec![wrote("a.exe", 60 * GB)], &mut |_| Facts::default());
        let Response::Alerts(alerts) = e.handle(Request::GetAlerts, 10) else {
            panic!()
        };
        let problem = alerts[0].problem.as_ref().unwrap();
        assert_eq!(problem.fixed_in.as_deref(), Some("2.0"));
        assert!(e.notices().is_empty());
        e.handle(Request::Dismiss(alerts[0].id), 10);
        assert!(e.notices().is_empty(), "the alert said it");
    }
    #[test]
    fn a_fix_listed_while_an_alert_is_open_is_still_told() {
        let mut e = open(vec![]);
        e.handle(list(""), 10);
        e.runs(app("a.exe"), Some("1.0.0.0".into()));
        e.tick(10, 240, vec![wrote("a.exe", 60 * GB)], &mut |_| Facts::default());
        let Response::Alerts(alerts) = e.handle(Request::GetAlerts, 10) else {
            panic!()
        };
        e.handle(list(r#""fixed_in":"2.0","#), 10);
        e.handle(Request::Snooze(alerts[0].id), 10);
        assert_eq!(e.notices().len(), 1);
    }

    #[test]
    fn an_unexplained_day_does_not_become_normal() {
        let mut e = engine();
        for day in 1..=7 {
            spike(&mut e, day, GB / 10);
        }
        spike(&mut e, 8, 5 * GB);
        for day in 9..30 {
            assert_eq!(spike(&mut e, day, 5 * GB), 1, "day {day}");
        }
        assert_eq!(alerts(&mut e)[0].typical, Some(GB / 10));
    }
    #[test]
    fn a_quiet_day_saves_nothing_between_events() {
        let mut e = engine();
        spike(&mut e, 10, 0);
        let before = e.saves();
        for k in 1..1000 {
            tick(&mut e, 10, 240 + k / 60, vec![wrote("a.exe", 1000)]);
        }
        assert_eq!(e.saves(), before);
    }
    #[test]
    fn day_change_alert_user_action_and_shutdown_each_save() {
        let mut e = engine();
        let mut before = e.saves();
        spike(&mut e, 10, 60 * GB);
        assert!(e.saves() > before, "alert");
        before = e.saves();
        answer(&mut e, Request::Snooze, 10);
        assert!(e.saves() > before, "user action");
        before = e.saves();
        e.save();
        assert!(e.saves() > before, "shutdown");
        before = e.saves();
        spike(&mut e, 11, 1);
        assert!(e.saves() > before, "day change");
    }
    #[test]
    fn totals_and_rewriting_carry_across_a_restart() {
        let disk = Restartable::new("carry");
        let mut e = disk.start();
        spike(&mut e, 10, 30 * GB);
        for n in 0..5 {
            rewrite_in(&mut e, 240 + n, FILE, 400 * MB);
        }
        e.save();
        drop(e);
        let mut e = disk.start();
        assert_eq!(rewrite_in(&mut e, 245, FILE, 400 * MB), 1);
        assert!(alerts(&mut e)[0].rewriting);
        assert_eq!(spike(&mut e, 10, 20 * GB), 1, "30 + 20 GB passes the daily cap");
    }
    #[test]
    fn what_is_expected_survives_a_restart() {
        let disk = Restartable::new("expected");
        let mut e = disk.start();
        rewrite(&mut e, 10, FILE);
        answer(&mut e, Request::Expected, 10);
        drop(e);
        let mut e = disk.start();
        assert_eq!(rewrite(&mut e, 11, FILE), 0);
        assert_eq!(e.handle(Request::DeleteHistory, 11), Response::Ok);
        assert_eq!(rewrite(&mut e, 12, FILE), 1);
    }
    #[test]
    fn a_waiting_alert_is_not_raised_again_by_a_restart() {
        let disk = Restartable::new("alerts");
        let mut e = disk.start();
        rewrite(&mut e, 10, FILE);
        let before = alerts(&mut e);
        drop(e);
        let mut e = disk.start();
        assert_eq!(alerts(&mut e), before);
        assert_eq!(rewrite_in(&mut e, 246, FILE, 400 * MB), 0);
        assert_eq!(alerts(&mut e).len(), 1);
        answer(&mut e, Request::Expected, 10);
        drop(e);
        assert!(alerts(&mut disk.start()).is_empty());
    }
    #[test]
    fn bad_index_keeps_previous() {
        let mut e = engine();
        let good = r#"{"entries":[{"program":"a.exe","publisher":"Acme","version":"1","typical_day":1,
            "busy_day":1000,"locations":[],"rewrite_ratio":1}]}"#;
        assert_eq!(e.handle(Request::SetIndex(good.into()), 10), Response::Ok);
        assert!(matches!(
            e.handle(Request::SetIndex("nope".into()), 10),
            Response::Error(_)
        ));
        spike(&mut e, 10, 2 * GB);
        assert_eq!(spike(&mut e, 11, 2 * GB), 1, "community entry still applies");
    }
    #[test]
    fn share_text_has_no_private_parts() {
        let mut e = engine();
        rewrite(
            &mut e,
            10,
            r"C:\Users\jsmith\AppData\Local\Acme\jsmith secret.json",
        );
        let id = alerts(&mut e)[0].id;
        let Response::Text(Some(text)) = e.handle(Request::ShareText(id), 10) else {
            panic!()
        };
        assert!(
            !text.to_lowercase().contains("jsmith") && !text.contains("secret"),
            "{text}"
        );
        assert!(text.contains("%LOCALAPPDATA%") && text.contains("1.2"), "{text}");
    }
    #[test]
    fn a_report_names_the_version_even_after_a_restart() {
        let disk = Restartable::new("share-version");
        let mut e = disk.start();
        rewrite(&mut e, 10, FILE);
        drop(e);
        let mut e = disk.start();
        let id = alerts(&mut e)[0].id;
        let Response::Text(Some(text)) = e.handle(Request::ShareText(id), 10) else {
            panic!()
        };
        assert!(text.contains("\"version\": \"1.2\""), "{text}");
    }
    #[test]
    fn sharing_after_midnight_counts_the_alert_day_once() {
        let mut e = engine();
        for day in 1..3 {
            spike(&mut e, day, GB);
        }
        spike(&mut e, 3, 60 * GB);
        let id = alerts(&mut e)[0].id;
        let before = e.handle(Request::ShareText(id), 3);
        spike(&mut e, 4, 0);
        assert_eq!(e.handle(Request::ShareText(id), 4), before);
    }
    #[test]
    fn top_writers_are_ordered_by_total() {
        let mut e = engine();
        tick(&mut e, 10, 240, vec![wrote("a.exe", 5), wrote("b.exe", 9)]);
        let top = |e: &mut Engine, day| match e.handle(Request::GetTop, day) {
            Response::Top { apps, days } => (apps, days),
            other => panic!("{other:?}"),
        };
        let both = vec![(app("b.exe"), 9), (app("a.exe"), 5)];
        assert_eq!(top(&mut e, 10), (both.clone(), 1), "nothing is saved yet");
        e.save();
        assert_eq!(top(&mut e, 12), (both.clone(), 3), "days off count as days");
        assert_eq!(top(&mut e, 16), (both, 7));
        assert_eq!(top(&mut e, 17), (vec![], 1));
    }
    #[test]
    fn what_a_day_amounts_to_follows_the_day_after_the_alert() {
        let mut e = engine();
        spike(&mut e, 10, 60 * GB);
        assert_eq!(alerts(&mut e)[0].a_day, Some(60 * GB));
        spike(&mut e, 10, 40 * GB);
        assert_eq!(alerts(&mut e)[0].a_day, Some(100 * GB), "it went on");
        spike(&mut e, 11, 5 * GB);
        assert_eq!(alerts(&mut e)[0].a_day, Some(100 * GB), "its own day only");
    }
    #[test]
    fn rewriting_spread_over_days_is_not_taken_for_one_day() {
        let mut e = engine();
        // Three hours an evening: six hours of use, but from the first to the last is 27 hours.
        for hour in [258, 259, 260, 282, 283, 284] {
            tick(&mut e, hour / 24, hour, vec![rewrote(hour, FILE, 450 * MB)]);
        }
        let a = &alerts(&mut e)[0];
        assert_eq!((a.rewritten, a.today), (2_700 * MB, 1_350 * MB));
        assert_eq!(a.a_day, Some(2_400 * MB));
    }
    /// Seven ordinary days, 1 to 7.
    fn ordinary_week(e: &mut Engine) {
        for day in 1..=7 {
            assert_eq!(spike(e, day, GB / 10), 0);
        }
    }
    #[test]
    fn one_unusual_day_is_quiet_and_a_second_within_a_week_is_not() {
        for (second, raised) in [(9, 1), (14, 1), (15, 0)] {
            let mut e = engine();
            ordinary_week(&mut e);
            assert_eq!(spike(&mut e, 8, 5 * GB), 0);
            assert_eq!(spike(&mut e, 8, GB), 0, "the same day is not a second one");
            assert_eq!(spike(&mut e, second, 5 * GB), raised, "{second}");
        }
    }
    #[test]
    fn a_large_job_once_a_week_never_alerts() {
        let mut e = engine();
        ordinary_week(&mut e);
        for day in 8..60 {
            let bytes = if day % 7 == 1 { 8 * GB } else { GB / 10 };
            assert_eq!(spike(&mut e, day, bytes), 0, "{day}");
        }
    }
    #[test]
    fn a_first_unusual_day_still_alerts_above_the_daily_cap() {
        let mut e = engine();
        ordinary_week(&mut e);
        assert_eq!(spike(&mut e, 8, 5 * GB), 0);
        assert_eq!(spike(&mut e, 8, 46 * GB), 1);
        assert_eq!(alerts(&mut e)[0].reason, Some(Reason::DailyCap));
    }
    #[test]
    fn an_unusual_day_is_saved_at_once_and_only_once() {
        let disk = Restartable::new("unusual");
        let mut e = disk.start();
        ordinary_week(&mut e);
        spike(&mut e, 8, 1);
        let before = e.saves();
        for _ in 0..5 {
            spike(&mut e, 8, 5 * GB);
        }
        assert_eq!(e.saves(), before + 1);
        drop(e);
        assert_eq!(spike(&mut disk.start(), 9, 5 * GB), 1);
    }
    #[test]
    fn a_first_unusual_day_that_could_not_be_saved_still_counts() {
        let disk = Restartable::new("unsaved-odd");
        let mut e = disk.start();
        ordinary_week(&mut e);
        spike(&mut e, 8, 1);
        let db = rusqlite::Connection::open(&disk.0).unwrap();
        db.execute_batch("ALTER TABLE odd RENAME TO away; CREATE VIEW odd AS SELECT * FROM away")
            .unwrap();
        assert_eq!(spike(&mut e, 8, 5 * GB), 0);
        assert_eq!(e.take_fault(), Some((Code::Save, Some(1))));
        assert_eq!(spike(&mut e, 15, 5 * GB), 0, "more than a week later");
        assert_eq!(spike(&mut e, 16, 5 * GB), 1);
    }
    #[test]
    fn a_day_the_user_expected_is_not_a_first_unusual_day() {
        let mut e = engine();
        ordinary_week(&mut e);
        spike(&mut e, 8, 60 * GB);
        answer(&mut e, Request::Expected, 8);
        assert_eq!(spike(&mut e, 9, 181 * GB), 1, "the cap");
        let mut e = engine();
        ordinary_week(&mut e);
        spike(&mut e, 8, 5 * GB);
        spike(&mut e, 9, 5 * GB);
        answer(&mut e, Request::Expected, 9);
        assert_eq!(spike(&mut e, 10, 14 * GB), 0);
    }
    #[test]
    fn an_app_that_rarely_runs_is_not_compared_to_zero() {
        let mut e = engine();
        spike(&mut e, 1, 3 * GB);
        for day in 2..20 {
            tick(&mut e, day, day * 24, vec![]);
            e.save();
        }
        assert_eq!(spike(&mut e, 20, 3 * GB), 0);
    }
    #[test]
    fn typical_waits_for_seven_days_of_the_app() {
        let mut e = engine();
        for day in 1..4 {
            spike(&mut e, day, GB / 10);
        }
        spike(&mut e, 4, 60 * GB);
        assert_eq!(alerts(&mut e)[0].typical, None);
    }
    #[test]
    fn alert_ids_do_not_repeat_after_a_restart() {
        let mut e = engine();
        e.start_ids_at(5_000);
        spike(&mut e, 10, 60 * GB);
        assert_eq!(alerts(&mut e)[0].id, 5_000);
    }
    #[test]
    fn alerts_hide_other_users_paths() {
        let mut e = engine();
        e.set_profile(Some(r"C:\Users\me".into()));
        rewrite(&mut e, 10, r"C:\Users\them\secret\x.db");
        assert_eq!(
            alerts(&mut e)[0].rewrites[0].path,
            r"C:\Users\(another user)\x.db"
        );
    }
    #[test]
    fn a_user_can_exclude_a_program_and_take_back_a_default() {
        let mut e = open(vec![app("steam.exe")]);
        let change = |add: &str, remove: &str| Request::SetExclusions {
            add: vec![app(add)],
            remove: vec![app(remove)],
        };
        assert_eq!(e.handle(change("a.exe", "steam.exe"), 10), Response::Ok);
        assert_eq!(
            e.handle(Request::GetExclusions, 10),
            Response::Apps(vec![app("a.exe")])
        );
        assert_eq!(spike(&mut e, 10, 80 * GB), 0);
        // Each change replaces the last.
        e.handle(change("b.exe", "steam.exe"), 10);
        assert_eq!(spike(&mut e, 10, 1), 1);
    }
    /// An engine on a file, so it can be started again.
    struct Restartable(std::path::PathBuf);
    impl Restartable {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("ww-{name}-{}", std::process::id()));
            let _ = std::fs::remove_file(&path);
            Self(path)
        }
        fn start(&self) -> Engine {
            Engine::new(Store::open(&self.0).unwrap(), Exclusions(vec![app("steam.exe")]))
        }
        fn break_table(&self, name: &str) {
            rusqlite::Connection::open(&self.0)
                .unwrap()
                .execute_batch(&format!("DROP TABLE {name}"))
                .unwrap();
        }
    }
    impl Drop for Restartable {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    #[test]
    fn deleting_history_leaves_no_path_behind() {
        let disk = Restartable::new("delete");
        let mut e = disk.start();
        rewrite(&mut e, 10, FILE);
        answer(&mut e, Request::Expected, 10);
        rewrite(&mut e, 11, r"C:\Acme\y.json");
        bursts(&mut e, 12..14, 24 * GB);
        e.handle(Request::DeleteHistory, 11);
        drop(e);
        assert!(alerts(&mut disk.start()).is_empty());
        let file = std::fs::read(&disk.0).unwrap();
        assert!(!file.windows(5).any(|w| w == b"a.exe"));
        for name in [b"x.json", b"y.json"] {
            assert!(!file.windows(6).any(|w| w == name));
        }
    }
    #[test]
    fn alerts_are_kept_as_long_as_history() {
        let mut e = engine();
        spike(&mut e, 10, 60 * GB);
        tick(&mut e, 100, 2_400, vec![]);
        assert_eq!(alerts(&mut e).len(), 1);
        tick(&mut e, 101, 2_424, vec![]);
        assert!(alerts(&mut e).is_empty());
    }
    #[test]
    fn choices_survive_a_restart_and_unchanged_ones_are_not_saved_again() {
        let disk = Restartable::new("choices");
        let index = r#"{"entries":[{"program":"b.exe","publisher":"Acme","version":"1","typical_day":1,
            "busy_day":1000,"locations":[],"rewrite_ratio":1}]}"#;
        let push = |e: &mut Engine| {
            for request in [
                Request::SetSensitivity(Sensitivity::Quiet),
                Request::SetIndex(index.into()),
                Request::SetExclusions {
                    add: vec![app("a.exe")],
                    remove: vec![app("steam.exe")],
                },
            ] {
                assert_eq!(e.handle(request, 10), Response::Ok);
            }
        };
        let mut e = disk.start();
        push(&mut e);
        let written = std::fs::metadata(&disk.0).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        push(&mut e);
        assert_eq!(std::fs::metadata(&disk.0).unwrap().modified().unwrap(), written);
        drop(e);
        let mut e = disk.start();
        assert_eq!(e.sensitivity, Sensitivity::Quiet);
        assert_eq!(
            e.handle(Request::GetExclusions, 10),
            Response::Apps(vec![app("a.exe")])
        );
        assert!(e.index.community(&app("b.exe")).is_some());
    }
    #[test]
    fn an_alert_lists_only_the_worst_files() {
        let mut e = engine();
        for hour in 0..6 {
            let files = (0..100)
                .map(|n| rewrote(240 + hour, &format!("f{n}"), 4 * MB + n))
                .collect();
            tick(&mut e, 10, 240 + hour, files);
        }
        let a = alerts(&mut e);
        assert_eq!((a[0].rewrites.len(), a[0].rewrites[0].path.as_str()), (20, "f99"));
    }
}
