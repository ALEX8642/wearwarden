//! Every decision the service makes. It does no I/O of its own beyond the store, and it saves
//! only on first install, day change, a new alert, a user action, and when told to.
use crate::diag::Code;
use crate::{
    guard::redact_other_users,
    index::{parse_index, Exclusions, Index},
    meter::Rewritten,
    paths::known_folders,
    protocol::{Request, Response},
    rules::{is_rewriting, judge, Reason, Sensitivity},
    sample::AppKey,
    scrub::{scrub_path, share_text, Signature},
    store::{Store, KEEP_DAYS},
    window::{Kept, Rewrite, Window},
};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::HashMap;

const MAX_ALERTS: usize = 50;
/// Files listed in one alert, worst first.
const MAX_FILES: usize = 20;
/// Bytes rewritten before a file is named in an alert about how much was written.
const WORTH_NAMING: u64 = 100_000_000;
/// Days of an app's own history before its "normal" is quoted.
const TYPICAL_AFTER: usize = 7;
// What is kept across restarts, by name.
const ALERTS: &str = "alerts";
const INDEX: &str = "index";
const SENSITIVITY: &str = "sensitivity";
const EXCLUSIONS: &str = "exclusions";
const REWRITING: &str = "rewriting";
const EXPECTED_FILES: &str = "expected_files";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Alert {
    pub id: u64,
    pub app: AppKey,
    pub today: u64,
    pub typical: Option<u64>,
    pub reason: Option<Reason>,
    pub rewrites: Vec<Rewrite>,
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
    /// Some writes were missed, so the figures are minimums.
    #[serde(default)]
    pub at_least: bool,
}

/// What one program wrote to files since the last tick.
#[derive(Debug, Clone, PartialEq)]
pub struct Activity {
    pub app: AppKey,
    pub written: u64,
    pub rewritten: Vec<Rewritten>,
}

/// Looked up only when there is something to say.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub version: Option<String>,
    pub drive_total: Option<u64>,
}

/// What a program was already reported for today.
#[derive(Debug, Clone, Copy, Default)]
struct Raised {
    volume: bool,
    rewriting: bool,
}

pub struct Engine {
    store: Store,
    exclusions: Exclusions,
    defaults: Vec<AppKey>,
    index: Index,
    sensitivity: Sensitivity,
    window: Window,
    day: u32,
    unsaved: HashMap<AppKey, u64>,
    raised: HashMap<AppKey, Raised>,
    alerts: Vec<Alert>,
    next_id: u64,
    versions: HashMap<AppKey, String>,
    /// The profile folder of the user alerts are shown to.
    profile: Option<String>,
    saves: u64,
    /// The last thing that failed, until the service records it.
    fault: Cell<Option<Code>>,
}

impl Engine {
    pub fn new(store: Store, exclusions: Exclusions) -> Self {
        let mut engine = Self {
            store,
            defaults: exclusions.0.clone(),
            exclusions,
            index: Index::default(),
            sensitivity: Sensitivity::default(),
            window: Window::default(),
            day: 0,
            unsaved: HashMap::new(),
            raised: HashMap::new(),
            alerts: Vec::new(),
            next_id: 1,
            versions: HashMap::new(),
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
            self.index = parse_index(text.as_bytes()).unwrap_or_default();
        }
        if let Some(kept) = self.kept::<Kept>(REWRITING) {
            self.window.restore(kept);
        }
        self.window
            .set_expected(self.kept(EXPECTED_FILES).unwrap_or_default());
    }

    fn kept<T: serde::de::DeserializeOwned>(&self, name: &str) -> Option<T> {
        serde_json::from_str(&self.store.kept(name).ok()??).ok()
    }

    fn keep(&self, name: &str, value: &str) {
        if self.store.keep(name, value).is_err() {
            self.fault.set(Some(Code::Save));
        }
    }

    /// The user's whole set of changes to the defaults.
    fn exclude(&mut self, add: &[AppKey], remove: &[AppKey]) {
        let kept = self.defaults.iter().filter(|a| !remove.contains(a));
        self.exclusions = Exclusions(kept.chain(add).cloned().collect());
    }

    pub fn take_fault(&mut self) -> Option<Code> {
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
        self.window.awake(hour);
        self.window.lost(hour);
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
                if self.store.prune(day).is_err() {
                    self.fault.set(Some(Code::Save));
                }
            }
            self.day = day;
            self.raised.clear();
            // Those already waiting for an answer need not be raised again after a restart.
            for a in self.alerts.iter().filter(|a| a.day == day) {
                let raised = self.raised.entry(a.app.clone()).or_default();
                raised.volume |= a.reason.is_some();
                raised.rewriting |= a.rewriting;
            }
        }
        self.window.awake(hour);
        let mut active: Vec<AppKey> = Vec::new();
        for a in activity {
            *self.unsaved.entry(a.app.clone()).or_default() += a.written;
            for file in &a.rewritten {
                self.window.add(&a.app, hour, file);
            }
            active.push(a.app);
        }
        active.sort_by(|a, b| (&a.program, &a.publisher).cmp(&(&b.program, &b.publisher)));
        active.dedup();
        active.iter().filter(|app| self.consider(app, facts)).count()
    }

    /// Raise an alert if this program deserves one that it has not had today.
    fn consider(&mut self, app: &AppKey, facts: &mut dyn FnMut(&AppKey) -> Facts) -> bool {
        let day = self.day;
        let raised = self.raised.get(app).copied().unwrap_or_default();
        let hours = self.window.rewritten(app);
        let rewriting = is_rewriting(&hours);
        let mut reason = self.reason(app, day);
        if reason.is_none() && !rewriting {
            return false;
        }
        let today = self.total(app, day);
        let (Ok(snoozed), Ok(expected), Some(history)) = (
            self.store.is_snoozed(app, day),
            self.store.is_expected(app, day, today),
            self.history(app, day),
        ) else {
            // Without the history there is nothing to judge against, or to say what was accepted.
            self.fault.set(Some(Code::History));
            return false;
        };
        reason = reason.filter(|_| !expected);
        let news = (reason.is_some() && !raised.volume) || (rewriting && !raised.rewriting);
        if snoozed || !news {
            return false;
        }
        let mut rewrites = self.window.files(app);
        if !rewriting {
            rewrites.retain(|r| r.written.saturating_sub(r.size) >= WORTH_NAMING);
        }
        rewrites.truncate(MAX_FILES);
        let facts = facts(app);
        if let Some(version) = facts.version {
            self.versions.insert(app.clone(), version);
        }
        self.alerts.retain(|a| &a.app != app);
        let id = self.next_id;
        self.next_id += 1;
        self.alerts.push(Alert {
            id,
            app: app.clone(),
            today,
            typical: percentile(&history, 50).filter(|_| history.len() >= TYPICAL_AFTER),
            reason,
            rewrites,
            drive_total: facts.drive_total,
            day,
            rewritten: hours.iter().sum(),
            hours: hours.len() as u32,
            rewriting,
            at_least: self.window.is_partial(),
        });
        if self.alerts.len() > MAX_ALERTS {
            self.alerts.remove(0);
        }
        self.raised.insert(
            app.clone(),
            Raised {
                volume: raised.volume || reason.is_some(),
                rewriting: raised.rewriting || rewriting,
            },
        );
        let odd = reason.is_some();
        self.save_with(|store| if odd { store.mark_odd(app, day) } else { Ok(()) });
        true
    }

    /// Alerts as the tray's user may see them.
    fn visible_alerts(&self) -> Vec<Alert> {
        let mut alerts = self.alerts.clone();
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
        let (day, unsaved) = (self.day, &self.unsaved);
        let rewriting = serde_json::to_string(&self.window.keep()).unwrap_or_default();
        let expected = serde_json::to_string(&self.window.expected()).unwrap_or_default();
        let alerts = serde_json::to_string(&self.alerts).unwrap_or_default();
        let saved = self.store.atomically(|store| {
            store.mark_running(day)?;
            for (app, bytes) in unsaved {
                store.add_day(app, day, *bytes)?;
            }
            store.settle_expected()?;
            store.keep(ALERTS, &alerts)?;
            store.keep(REWRITING, &rewriting)?;
            store.keep(EXPECTED_FILES, &expected)?;
            also(store)
        });
        // Anything that fails to save stays in memory for next time.
        if saved.is_err() {
            self.fault.set(Some(Code::Save));
            return false;
        }
        self.unsaved.clear();
        self.saves += 1;
        true
    }

    pub fn handle(&mut self, request: Request, day: u32) -> Response {
        match request {
            Request::GetAlerts => Response::Alerts(self.visible_alerts()),
            Request::Expected(id) => {
                let alert = self.alerts.iter().find(|a| a.id == id).cloned();
                let before = self.window.clone();
                if let Some(a) = alert.filter(|a| !a.rewrites.is_empty()) {
                    self.window.expect(&a.app, &a.rewrites, a.rewritten, a.hours);
                }
                let answer = self.answer(id, |store, a| match a.reason {
                    Some(_) => store.set_expected(&a.app, a.day, a.today),
                    None => Ok(()),
                });
                if answer != Response::Ok {
                    self.window = before;
                }
                answer
            }
            Request::Snooze(id) => self.answer(id, |store, a| store.snooze(&a.app, day + 7)),
            Request::Dismiss(id) => self.answer(id, |_, _| Ok(())),
            Request::ShareText(id) => Response::Text(self.share(id)),
            Request::DeleteHistory => {
                self.unsaved.clear();
                self.alerts.clear();
                self.window.clear();
                self.raised.clear();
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
            Request::GetTop => Response::Top(self.top(day.saturating_sub(6))),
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
        if history.is_err() {
            self.fault.set(Some(Code::History));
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

    fn top(&self, since: u32) -> Vec<(AppKey, u64)> {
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
        top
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
            .map(|r| r.written / r.size)
            .max()
            .unwrap_or(1);
        share_text(
            &alert.app,
            Signature {
                program: String::new(),
                publisher: String::new(),
                version: self.versions.get(&alert.app).cloned().unwrap_or_default(),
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
        }
    }
    fn rewrote(path: &str, bytes: u64) -> Activity {
        Activity {
            app: app("a.exe"),
            written: bytes,
            rewritten: vec![Rewritten {
                path: path.into(),
                size: 1_000,
                bytes,
            }],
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
    /// Rewrite steadily for six hours of this day.
    fn rewrite(e: &mut Engine, day: u32, path: &str) -> usize {
        (0..6)
            .map(|n| tick(e, day, day * 24 + n, vec![rewrote(path, 400 * MB)]))
            .sum()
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
            assert_eq!(tick(&mut e, 10, 240 + n, vec![rewrote(FILE, 400 * MB)]), 0);
        }
        assert_eq!(tick(&mut e, 10, 245, vec![rewrote(FILE, 400 * MB)]), 1);
        let a = &alerts(&mut e)[0];
        assert_eq!((a.reason, a.rewriting, a.at_least), (None, true, false));
        assert_eq!((a.rewritten, a.hours), (2_400 * MB, 6));
        assert_eq!((a.rewrites.len(), a.rewrites[0].path.as_str()), (1, FILE));
    }
    #[test]
    fn a_slow_rewriter_like_the_first_one_found_is_caught_within_a_day() {
        // Intel's program: about 88 MB every ten minutes, in short evenings of four hours.
        let mut e = engine();
        let mut raised = 0;
        for day in 10..12 {
            for tick_ in 0..24 {
                raised += tick(
                    &mut e,
                    day,
                    day * 24 + 18 + tick_ / 6,
                    vec![rewrote(FILE, 88 * MB)],
                );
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
        assert_eq!(e.take_fault(), Some(Code::History));
        assert_eq!(rewrite(&mut e, 10, FILE), 0);
        assert_eq!(e.take_fault(), Some(Code::History));
        assert!(alerts(&mut e).is_empty());
        e.save();
        assert_eq!(e.take_fault(), Some(Code::Save));
        assert_eq!(e.take_fault(), None);
    }
    #[test]
    fn an_alert_stays_when_its_answer_cannot_be_saved() {
        for (table, request) in [
            ("expected", Request::Expected as fn(u64) -> Request),
            ("mutes", Request::Snooze),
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
                let same = rewrote(r"C:\Acme\w-12.db", 500 * MB);
                assert_eq!(tick(&mut e, day, day * 24 + hour, vec![same]), 0);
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
    #[test]
    fn an_unexplained_day_does_not_become_normal() {
        let mut e = engine();
        for day in 1..=7 {
            spike(&mut e, day, GB / 10);
        }
        for day in 8..30 {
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
            tick(&mut e, 10, 240 + n, vec![rewrote(FILE, 400 * MB)]);
        }
        e.save();
        drop(e);
        let mut e = disk.start();
        assert_eq!(tick(&mut e, 10, 245, vec![rewrote(FILE, 400 * MB)]), 1);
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
        assert_eq!(tick(&mut e, 10, 246, vec![rewrote(FILE, 400 * MB)]), 0);
        assert_eq!(alerts(&mut e), before);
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
        assert_eq!(spike(&mut e, 10, 2 * GB), 1, "community entry still applies");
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
        let Response::Top(top) = e.handle(Request::GetTop, 10) else {
            panic!()
        };
        assert_eq!(top, vec![(app("b.exe"), 9), (app("a.exe"), 5)]);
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
        e.handle(Request::DeleteHistory, 11);
        drop(e);
        assert!(alerts(&mut disk.start()).is_empty());
        let file = std::fs::read(&disk.0).unwrap();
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
            let files = (0..100).map(|n| rewrote(&format!("f{n}"), 4 * MB + n)).collect();
            tick(&mut e, 10, 240 + hour, files);
        }
        let a = alerts(&mut e);
        assert_eq!((a[0].rewrites.len(), a[0].rewrites[0].path.as_str()), (20, "f99"));
    }
}
