//! Every decision the service makes. It does no I/O of its own beyond the store, and it saves
//! only on first install, day change, a new alert, a user action, and when told to.
use crate::diag::Code;
use crate::{
    guard::redact_other_users,
    index::{parse_index, Exclusions, Index},
    paths::known_folders,
    protocol::{Request, Response},
    rewrite::{find_rewrites, FileEvent, Rewrite},
    rules::{judge, Reason, Sensitivity},
    sample::{Accumulator, AppKey, ProcSample},
    scrub::{scrub_path, share_text, Signature},
    store::{Store, KEEP_DAYS},
};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};

/// One-minute ticks before the first-install look at the heaviest writers.
pub const FIRST_RUN_TICKS: u32 = 60;
const HEAVIEST: usize = 5;
const EXCLUDED_EVERY_DAYS: u32 = 7;
const MAX_ALERTS: usize = 50;
/// Files listed in one alert, worst first.
const MAX_FILES: usize = 20;
/// Days of an app's own history before its "normal" is quoted.
const TYPICAL_AFTER: usize = 7;
const FIRST_RUN_DONE: &str = "first_run_done";
// What is kept across restarts, by name.
const ALERTS: &str = "alerts";
const INDEX: &str = "index";
const SENSITIVITY: &str = "sensitivity";
const EXCLUSIONS: &str = "exclusions";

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
}

/// A request to trace these processes' file writes.
#[derive(Debug, Clone, PartialEq)]
pub struct Inspect {
    pub app: AppKey,
    /// Process ids with when each started, as an id can be reused before the trace begins.
    pub pids: Vec<(u32, u64)>,
    /// The day it was asked for: the trace can end after midnight.
    pub day: u32,
}

pub struct Engine {
    store: Store,
    exclusions: Exclusions,
    defaults: Vec<AppKey>,
    drive_total: Option<u64>,
    index: Index,
    sensitivity: Sensitivity,
    accumulator: Accumulator,
    primed: bool,
    day: u32,
    unsaved: HashMap<AppKey, u64>,
    pids: HashMap<AppKey, Vec<(u32, u64)>>,
    inspected_today: HashSet<AppKey>,
    excluded_looked: HashMap<AppKey, u32>,
    ticks: u32,
    first_run_done: bool,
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
        let first_run_done = store.has_flag(FIRST_RUN_DONE).unwrap_or(false);
        let mut engine = Self {
            store,
            defaults: exclusions.0.clone(),
            drive_total: None,
            exclusions,
            index: Index::default(),
            sensitivity: Sensitivity::default(),
            accumulator: Accumulator::default(),
            primed: false,
            day: 0,
            unsaved: HashMap::new(),
            pids: HashMap::new(),
            inspected_today: HashSet::new(),
            excluded_looked: HashMap::new(),
            ticks: 0,
            first_run_done,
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

    pub fn set_drive_total(&mut self, bytes: Option<u64>) {
        self.drive_total = bytes;
    }

    pub fn set_profile(&mut self, profile: Option<String>) {
        self.profile = profile;
    }

    pub fn needs_version(&self, app: &AppKey) -> bool {
        !self.versions.contains_key(app)
    }

    pub fn set_version(&mut self, app: AppKey, version: String) {
        self.versions.insert(app, version);
    }

    /// Call about once a minute. Returns the apps to trace now.
    pub fn tick(&mut self, day: u32, samples: &[ProcSample]) -> Vec<Inspect> {
        if day != self.day {
            if self.primed {
                self.alerts.retain(|a| a.day >= day.saturating_sub(KEEP_DAYS));
                self.save();
                if self.store.prune(day).is_err() {
                    self.fault.set(Some(Code::Save));
                }
                self.inspected_today.clear();
            }
            self.day = day;
        }
        self.pids.clear();
        for s in samples {
            self.pids
                .entry(s.app.clone())
                .or_default()
                .push((s.pid, s.started));
        }
        let new = self.accumulator.add(samples);
        if !self.primed {
            self.primed = true;
            return Vec::new();
        }
        for (app, bytes) in new.iter().filter(|(_, b)| **b > 0) {
            *self.unsaved.entry(app.clone()).or_default() += bytes;
        }
        self.ticks = self.ticks.saturating_add(1);

        let mut wanted: Vec<AppKey> = new
            .keys()
            .filter(|app| self.reason(app, day).is_some())
            .cloned()
            .collect();
        wanted.sort_by(|a, b| a.program.cmp(&b.program));
        if !self.first_run_done && self.ticks >= FIRST_RUN_TICKS {
            self.first_run_done = true;
            wanted.extend(self.heaviest());
        }
        if self.ticks >= FIRST_RUN_TICKS {
            for app in self.heaviest() {
                let due = self
                    .excluded_looked
                    .get(&app)
                    .is_none_or(|d| day >= d + EXCLUDED_EVERY_DAYS);
                if due && self.exclusions.contains(&app) {
                    self.excluded_looked.insert(app.clone(), day);
                    wanted.push(app);
                }
            }
        }
        wanted
            .into_iter()
            .filter_map(|app| {
                let pids = self.pids.get(&app)?.clone();
                self.inspected_today
                    .insert(app.clone())
                    .then_some(Inspect { app, pids, day })
            })
            .collect()
    }

    /// The result of a trace. An empty list means it saw nothing or could not run.
    pub fn inspected(&mut self, job: &Inspect, events: Vec<FileEvent>) {
        let app = &job.app;
        let mut rewrites = find_rewrites(&events);
        rewrites.truncate(MAX_FILES);
        let reason = self.reason(app, job.day);
        if reason.is_none() && rewrites.is_empty() {
            return;
        }
        let today = self.total(app, job.day);
        let muted = self.store.is_muted(app, job.day, today, !rewrites.is_empty());
        // Without the history there is nothing to judge against, or to say what was accepted.
        let (Ok(muted), Some(history)) = (muted, self.history(app, job.day)) else {
            self.fault.set(Some(Code::History));
            return;
        };
        if muted {
            return;
        }
        self.alerts.retain(|a| &a.app != app);
        let id = self.next_id;
        self.next_id += 1;
        let typical = percentile(&history, 50).filter(|_| history.len() >= TYPICAL_AFTER);
        let drive_total = self.drive_total;
        self.alerts.push(Alert {
            id,
            app: app.clone(),
            today,
            typical,
            reason,
            rewrites,
            drive_total,
            day: job.day,
        });
        if self.alerts.len() > MAX_ALERTS {
            self.alerts.remove(0);
        }
        self.save();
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
        let (day, unsaved, first_run_done) = (self.day, &self.unsaved, self.first_run_done);
        let alerts = serde_json::to_string(&self.alerts).unwrap_or_default();
        let saved = self.store.atomically(|store| {
            store.mark_running(day)?;
            for (app, bytes) in unsaved {
                store.add_day(app, day, *bytes)?;
            }
            if first_run_done {
                store.set_flag(FIRST_RUN_DONE)?;
            }
            store.keep(ALERTS, &alerts)?;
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
            Request::Expected(id) => self.answer(id, |store, a| {
                store.set_expected(&a.app, a.today, !a.rewrites.is_empty())
            }),
            Request::Snooze(id) => self.answer(id, |store, a| store.snooze(&a.app, day + 7)),
            Request::Dismiss(id) => self.answer(id, |_, _| Ok(())),
            Request::ShareText(id) => Response::Text(self.share(id)),
            Request::DeleteHistory => {
                self.unsaved.clear();
                self.alerts.clear();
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

    fn heaviest(&self) -> Vec<AppKey> {
        self.top(self.day)
            .into_iter()
            .take(HEAVIEST)
            .map(|(app, _)| app)
            .collect()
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
    use crate::{
        protocol::{Request, Response},
        rewrite::FileEvent,
        sample::{AppKey, ProcSample},
        store::Store,
    };

    const GB: u64 = 1_000_000_000;

    fn app(name: &str) -> AppKey {
        AppKey {
            publisher: Some("Acme".into()),
            program: name.into(),
        }
    }
    fn p(pid: u32, name: &str, written: u64) -> ProcSample {
        ProcSample {
            pid,
            started: 1,
            app: app(name),
            written,
        }
    }
    fn job(day: u32) -> Inspect {
        Inspect {
            app: app("a.exe"),
            pids: vec![(1, 1)],
            day,
        }
    }
    fn engine() -> Engine {
        Engine::new(
            Store::open(std::path::Path::new(":memory:")).unwrap(),
            Exclusions::default(),
        )
    }
    fn rewriting() -> Vec<FileEvent> {
        vec![FileEvent::Write {
            path: r"C:\ProgramData\Acme\x.json".into(),
            bytes: GB,
            end_offset: 1_000,
        }]
    }
    fn alerts(e: &mut Engine) -> Vec<Alert> {
        match e.handle(Request::GetAlerts, 10) {
            Response::Alerts(a) => a,
            other => panic!("{other:?}"),
        }
    }
    /// Prime, then write `bytes` in one tick.
    fn spike(e: &mut Engine, bytes: u64) -> Vec<Inspect> {
        e.tick(10, &[p(1, "a.exe", 0)]);
        e.tick(10, &[p(1, "a.exe", bytes)])
    }

    #[test]
    fn unreadable_history_is_a_fault_not_a_new_program() {
        let path = std::env::temp_dir().join(format!("ww-broken-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut e = Engine::new(Store::open(&path).unwrap(), Exclusions::default());
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute_batch("DROP TABLE writes")
            .unwrap();
        assert!(spike(&mut e, 60 * GB).is_empty());
        assert_eq!(e.take_fault(), Some(Code::History));
        e.inspected(&job(10), rewriting());
        assert!(alerts(&mut e).is_empty());
        e.save();
        assert_eq!(e.take_fault(), Some(Code::Save));
        assert_eq!(e.take_fault(), None);
        let _ = std::fs::remove_file(&path);
    }
    #[test]
    fn an_alert_stays_when_its_answer_cannot_be_saved() {
        let disk = Restartable::new("unanswered");
        let mut e = disk.start();
        spike(&mut e, 60 * GB);
        e.inspected(&job(10), vec![]);
        rusqlite::Connection::open(&disk.0)
            .unwrap()
            .execute_batch("DROP TABLE mutes")
            .unwrap();
        let id = alerts(&mut e)[0].id;
        assert!(matches!(e.handle(Request::Expected(id), 10), Response::Error(_)));
        assert_eq!(alerts(&mut e).len(), 1);
    }
    #[test]
    fn a_dismissal_that_cannot_be_saved_is_not_done() {
        let disk = Restartable::new("undismissed");
        let mut e = disk.start();
        spike(&mut e, 60 * GB);
        e.inspected(&job(10), vec![]);
        rusqlite::Connection::open(&disk.0)
            .unwrap()
            .execute_batch("DROP TABLE kept")
            .unwrap();
        let id = alerts(&mut e)[0].id;
        assert!(matches!(e.handle(Request::Dismiss(id), 10), Response::Error(_)));
        assert!(matches!(e.handle(Request::Snooze(id), 10), Response::Error(_)));
        assert_eq!(alerts(&mut e).len(), 1);
        let muted = e.store.is_muted(&app("a.exe"), 11, 60 * GB, false).unwrap();
        assert!(!muted, "nothing is half done");
    }
    #[test]
    fn sharing_after_midnight_counts_the_alert_day_once() {
        let mut e = engine();
        let mut total = 0;
        day_of(&mut e, 1, &mut total, 0);
        for day in 1..3 {
            day_of(&mut e, day, &mut total, GB);
        }
        day_of(&mut e, 3, &mut total, 60 * GB);
        e.inspected(&job(3), vec![]);
        let id = alerts(&mut e)[0].id;
        let before = e.handle(Request::ShareText(id), 3);
        e.tick(4, &[p(1, "a.exe", total)]);
        assert_eq!(e.handle(Request::ShareText(id), 4), before);
    }
    #[test]
    fn a_dismissed_alert_goes_but_rewriting_is_heard_again() {
        let mut e = engine();
        spike(&mut e, 60 * GB);
        e.inspected(&job(10), rewriting());
        let id = alerts(&mut e)[0].id;
        assert_eq!(e.handle(Request::Dismiss(id), 10), Response::Ok);
        assert!(alerts(&mut e).is_empty());
        e.inspected(&job(11), rewriting());
        assert_eq!(alerts(&mut e).len(), 1);
    }
    #[test]
    fn what_was_written_before_start_is_not_counted() {
        let mut e = engine();
        assert!(e.tick(10, &[p(1, "a.exe", 900 * GB)]).is_empty());
        assert!(e.tick(10, &[p(1, "a.exe", 900 * GB)]).is_empty());
    }
    #[test]
    fn suspect_inspected_once_per_day() {
        let mut e = engine();
        let first = spike(&mut e, 60 * GB);
        assert_eq!(
            first,
            vec![Inspect {
                app: app("a.exe"),
                pids: vec![(1, 1)],
                day: 10
            }]
        );
        assert!(e.tick(10, &[p(1, "a.exe", 70 * GB)]).is_empty());
        assert!(!e.tick(11, &[p(1, "a.exe", 140 * GB)]).is_empty());
    }
    #[test]
    fn inspection_raises_one_alert_with_what_it_found() {
        let mut e = engine();
        spike(&mut e, 60 * GB);
        assert!(alerts(&mut e).is_empty());
        e.inspected(&job(10), rewriting());
        let a = alerts(&mut e);
        assert_eq!((a.len(), a[0].today, a[0].rewrites.len()), (1, 60 * GB, 1));
        assert_eq!(a[0].reason, Some(Reason::DailyCap));
    }
    #[test]
    fn first_run_inspects_heaviest() {
        let mut e = engine();
        let names = ["a", "b", "c", "d", "e", "f"];
        let at = |k: u64| -> Vec<ProcSample> {
            names
                .iter()
                .enumerate()
                .map(|(i, n)| p(i as u32, n, k * (i as u64 + 1) * 1_000_000))
                .collect()
        };
        for tick in 0..FIRST_RUN_TICKS {
            assert!(e.tick(10, &at(u64::from(tick))).is_empty());
        }
        let got: Vec<_> = e.tick(10, &at(100)).into_iter().map(|i| i.app.program).collect();
        assert_eq!(got, ["f", "e", "d", "c", "b"]);
    }
    #[test]
    fn a_quiet_app_without_rewrites_raises_nothing() {
        let mut e = engine();
        e.inspected(&job(10), vec![]);
        assert!(alerts(&mut e).is_empty());
    }
    #[test]
    fn excluded_app_alerts_only_on_rewrites() {
        let mut e = Engine::new(
            Store::open(std::path::Path::new(":memory:")).unwrap(),
            Exclusions(vec![app("a.exe")]),
        );
        assert!(spike(&mut e, 80 * GB).is_empty());
        e.inspected(&job(10), vec![]);
        assert!(alerts(&mut e).is_empty());
        e.inspected(&job(10), rewriting());
        assert_eq!(alerts(&mut e)[0].reason, None);
    }
    #[test]
    fn quiet_day_saves_nothing_between_events() {
        let mut e = engine();
        e.tick(10, &[p(1, "a.exe", 0)]);
        let after_first_install = e.saves();
        for k in 1..1000 {
            e.tick(10, &[p(1, "a.exe", k * 1000)]);
        }
        assert_eq!(e.saves(), after_first_install);
    }
    #[test]
    fn day_change_alert_user_action_and_shutdown_each_save() {
        let mut e = engine();
        spike(&mut e, 60 * GB);
        let mut before = e.saves();
        e.inspected(&job(10), vec![]);
        assert!(e.saves() > before, "alert");
        before = e.saves();
        e.handle(Request::Snooze(1), 10);
        assert!(e.saves() > before, "user action");
        before = e.saves();
        e.save();
        assert!(e.saves() > before, "shutdown");
        before = e.saves();
        e.tick(11, &[p(1, "a.exe", 60 * GB)]);
        assert!(e.saves() > before, "day change");
    }
    #[test]
    fn totals_carry_across_a_restart() {
        let dir = std::env::temp_dir().join(format!("ww-engine-{}", std::process::id()));
        let _ = std::fs::remove_file(&dir);
        let mut e = Engine::new(Store::open(&dir).unwrap(), Exclusions::default());
        spike(&mut e, 30 * GB);
        e.save();
        drop(e);
        let mut e = Engine::new(Store::open(&dir).unwrap(), Exclusions::default());
        assert!(
            !spike(&mut e, 30 * GB).is_empty(),
            "30 + 30 GB passes the daily cap"
        );
        drop(e); // Windows cannot delete an open file
        std::fs::remove_file(&dir).unwrap();
    }
    #[test]
    fn expected_app_stays_quiet_until_rewriting_starts() {
        let mut e = engine();
        spike(&mut e, 60 * GB);
        e.inspected(&job(10), vec![]);
        let id = alerts(&mut e)[0].id;
        e.handle(Request::Expected(id), 10);
        e.tick(11, &[p(1, "a.exe", 120 * GB)]);
        e.inspected(&job(11), vec![]);
        assert!(alerts(&mut e).is_empty());
        e.inspected(&job(11), rewriting());
        assert_eq!(alerts(&mut e).len(), 1);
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
        assert!(!spike(&mut e, 2 * GB).is_empty(), "community entry still applies");
    }
    #[test]
    fn share_text_has_no_private_parts() {
        let mut e = engine();
        spike(&mut e, 60 * GB);
        e.inspected(
            &job(10),
            vec![FileEvent::Write {
                path: r"C:\Users\jsmith\AppData\Local\Acme\jsmith secret.json".into(),
                bytes: GB,
                end_offset: 1_000,
            }],
        );
        let id = alerts(&mut e)[0].id;
        let Response::Text(Some(text)) = e.handle(Request::ShareText(id), 10) else {
            panic!()
        };
        assert!(
            !text.to_lowercase().contains("jsmith") && !text.contains("secret"),
            "{text}"
        );
        assert!(text.contains("%LOCALAPPDATA%"));
    }
    #[test]
    fn top_writers_are_ordered_by_total() {
        let mut e = engine();
        e.tick(10, &[p(1, "a.exe", 0), p(2, "b.exe", 0)]);
        e.tick(10, &[p(1, "a.exe", 5), p(2, "b.exe", 9)]);
        let Response::Top(top) = e.handle(Request::GetTop, 10) else {
            panic!()
        };
        assert_eq!(top, vec![(app("b.exe"), 9), (app("a.exe"), 5)]);
    }
    /// One day on which the app writes `bytes`.
    fn day_of(e: &mut Engine, day: u32, total: &mut u64, bytes: u64) -> Vec<Inspect> {
        *total += bytes;
        e.tick(day, &[p(1, "a.exe", *total)])
    }
    #[test]
    fn an_app_that_rarely_runs_is_not_compared_to_zero() {
        let mut e = engine();
        let mut total = 0;
        day_of(&mut e, 1, &mut total, 0);
        day_of(&mut e, 1, &mut total, 3 * GB);
        for day in 2..20 {
            e.tick(day, &[]);
            e.save();
        }
        assert!(day_of(&mut e, 20, &mut total, 3 * GB).is_empty());
    }
    #[test]
    fn typical_waits_for_seven_days_of_the_app() {
        let mut e = engine();
        let mut total = 0;
        day_of(&mut e, 1, &mut total, 0);
        for day in 1..4 {
            day_of(&mut e, day, &mut total, GB / 10);
        }
        day_of(&mut e, 4, &mut total, 60 * GB);
        e.inspected(&job(4), vec![]);
        assert_eq!(alerts(&mut e)[0].typical, None);
    }
    #[test]
    fn alert_ids_do_not_repeat_after_a_restart() {
        let mut e = engine();
        e.start_ids_at(5_000);
        spike(&mut e, 60 * GB);
        e.inspected(&job(10), vec![]);
        assert_eq!(alerts(&mut e)[0].id, 5_000);
    }
    #[test]
    fn alerts_hide_other_users_paths() {
        let mut e = engine();
        e.set_profile(Some(r"C:\Users\me".into()));
        spike(&mut e, 60 * GB);
        let theirs = FileEvent::Write {
            path: r"C:\Users\them\secret\x.db".into(),
            bytes: GB,
            end_offset: 9,
        };
        e.inspected(&job(10), vec![theirs]);
        assert_eq!(
            alerts(&mut e)[0].rewrites[0].path,
            r"C:\Users\(another user)\x.db"
        );
    }
    #[test]
    fn a_user_can_exclude_a_program_and_take_back_a_default() {
        let mut e = Engine::new(
            Store::open(std::path::Path::new(":memory:")).unwrap(),
            Exclusions(vec![app("steam.exe")]),
        );
        let change = Request::SetExclusions {
            add: vec![app("a.exe")],
            remove: vec![app("steam.exe")],
        };
        assert_eq!(e.handle(change, 10), Response::Ok);
        let Response::Apps(now) = e.handle(Request::GetExclusions, 10) else {
            panic!()
        };
        assert_eq!(now, vec![app("a.exe")]);
        assert!(spike(&mut e, 80 * GB).is_empty());
    }
    #[test]
    fn exclusion_changes_are_not_cumulative() {
        let mut e = engine();
        e.handle(
            Request::SetExclusions {
                add: vec![app("a.exe")],
                remove: vec![],
            },
            10,
        );
        e.handle(
            Request::SetExclusions {
                add: vec![],
                remove: vec![],
            },
            10,
        );
        assert!(!spike(&mut e, 80 * GB).is_empty());
    }
    #[test]
    fn alerts_carry_the_drive_total() {
        let mut e = engine();
        e.set_drive_total(Some(7_000 * GB));
        spike(&mut e, 60 * GB);
        e.inspected(&job(10), vec![]);
        assert_eq!(alerts(&mut e)[0].drive_total, Some(7_000 * GB));
    }
    #[test]
    fn a_trace_that_ends_after_midnight_is_judged_by_its_own_day() {
        let mut e = engine();
        let jobs = spike(&mut e, 60 * GB);
        e.tick(11, &[p(1, "a.exe", 60 * GB)]);
        e.inspected(&jobs[0], vec![]);
        let a = alerts(&mut e);
        assert_eq!((a[0].today, a[0].reason), (60 * GB, Some(Reason::DailyCap)));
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
    }
    impl Drop for Restartable {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    #[test]
    fn unanswered_alerts_survive_a_restart_and_answered_ones_do_not_return() {
        let disk = Restartable::new("alerts");
        let mut e = disk.start();
        spike(&mut e, 60 * GB);
        e.inspected(&job(10), rewriting());
        let before = alerts(&mut e);
        drop(e);
        let mut e = disk.start();
        assert_eq!(alerts(&mut e), before);
        e.handle(Request::Expected(before[0].id), 10);
        drop(e);
        let mut e = disk.start();
        assert!(alerts(&mut e).is_empty());
    }
    #[test]
    fn deleting_history_deletes_kept_alerts() {
        let disk = Restartable::new("delete");
        let mut e = disk.start();
        spike(&mut e, 60 * GB);
        e.inspected(&job(10), rewriting());
        e.handle(Request::DeleteHistory, 10);
        drop(e);
        assert!(alerts(&mut disk.start()).is_empty());
        let file = std::fs::read(&disk.0).unwrap();
        assert!(
            !file.windows(6).any(|w| w == b"x.json"),
            "no path left in the file"
        );
    }
    #[test]
    fn alerts_are_kept_as_long_as_history() {
        let mut e = engine();
        spike(&mut e, 60 * GB);
        e.inspected(&job(10), vec![]);
        e.tick(100, &[]);
        assert_eq!(alerts(&mut e).len(), 1);
        e.tick(101, &[]);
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
        let many = (0..500).map(|n| FileEvent::Write {
            path: format!("{n}"),
            bytes: GB + n,
            end_offset: 1,
        });
        e.inspected(&job(10), many.collect());
        let a = alerts(&mut e);
        assert_eq!((a[0].rewrites.len(), a[0].rewrites[0].path.as_str()), (20, "499"));
    }
}
