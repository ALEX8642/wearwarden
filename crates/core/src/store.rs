use crate::sample::AppKey;
use rusqlite::{params, Connection, OptionalExtension, Result};
use std::path::Path;

pub const KEEP_DAYS: u32 = 90;
const REALERT_MULTIPLE: u64 = 3;
/// Keeps three times what is expected within what SQLite can hold.
const MOST_EXPECTED: u64 = i64::MAX as u64 / REALERT_MULTIPLE;

/// Local history. Days count from 1970 in local time. Unsigned apps have publisher ''.
pub struct Store(Connection);

fn publisher(app: &AppKey) -> &str {
    app.publisher.as_deref().unwrap_or("")
}

/// SQLite's own number for what went wrong, such as 13 for a full disk.
pub fn error_number(e: &rusqlite::Error) -> Option<i32> {
    e.sqlite_error().map(|e| e.extended_code.get())
}

fn int(bytes: u64) -> i64 {
    i64::try_from(bytes).unwrap_or(i64::MAX)
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let store = Self(Connection::open(path)?);
        let version: u32 = store.0.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version == 0 {
            store.atomically(Self::set_up)?;
        }
        Ok(store)
    }

    /// Make the tables, or take over those of the first alphas. They counted network traffic too, so
    /// their totals, and the alerts and answers that came of them, are not comparable.
    fn set_up(&self) -> Result<()> {
        self.0.execute_batch(
            "DROP TABLE IF EXISTS writes; DROP TABLE IF EXISTS days; DROP TABLE IF EXISTS flags;
             CREATE TABLE writes(publisher TEXT, program TEXT, day INTEGER, bytes INTEGER,
                 PRIMARY KEY(publisher, program, day));
             CREATE TABLE expected(publisher TEXT, program TEXT, day INTEGER, answered INTEGER, bytes INTEGER,
                 PRIMARY KEY(publisher, program));
             CREATE TABLE odd(publisher TEXT, program TEXT, day INTEGER, PRIMARY KEY(publisher, program, day));
             CREATE TABLE snoozed(publisher TEXT, program TEXT, until_day INTEGER,
                 PRIMARY KEY(publisher, program));
             CREATE TABLE IF NOT EXISTS mutes(publisher TEXT, program TEXT, until_day INTEGER);
             INSERT INTO snoozed SELECT publisher, program, until_day FROM mutes WHERE until_day > 0;
             DROP TABLE mutes;
             CREATE TABLE IF NOT EXISTS kept(name TEXT PRIMARY KEY, value TEXT NOT NULL);
             DELETE FROM kept WHERE name = 'alerts';
             PRAGMA user_version = 1;",
        )
    }

    /// Run several writes as one transaction.
    pub fn atomically(&self, work: impl FnOnce(&Self) -> Result<()>) -> Result<()> {
        let transaction = self.0.unchecked_transaction()?;
        work(self)?;
        transaction.commit()
    }

    /// Adds to the day's total.
    pub fn add_day(&self, app: &AppKey, day: u32, bytes: u64) -> Result<()> {
        self.0.execute(
            "INSERT INTO writes VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(publisher, program, day) DO UPDATE SET bytes = bytes + excluded.bytes",
            params![publisher(app), app.program, day, int(bytes)],
        )?;
        Ok(())
    }

    /// Daily totals before `before`, for the days on which the app wrote anything and raised no
    /// alert that is still unexplained.
    pub fn history(&self, app: &AppKey, before: u32) -> Result<Vec<u64>> {
        let mut query = self.0.prepare(
            "SELECT bytes FROM writes
             WHERE publisher = ?1 AND program = ?2 AND day < ?3 AND bytes > 0
                 AND day NOT IN (SELECT day FROM odd WHERE publisher = ?1 AND program = ?2)
             ORDER BY day",
        )?;
        let rows = query.query_map(params![publisher(app), app.program, before], |r| {
            r.get::<_, i64>(0)
        })?;
        rows.map(|r| r.map(|b| b.max(0) as u64)).collect()
    }

    pub fn prune(&self, today: u32) -> Result<()> {
        let oldest = today.saturating_sub(KEEP_DAYS);
        self.0.execute("DELETE FROM writes WHERE day < ?1", [oldest])?;
        self.0.execute("DELETE FROM odd WHERE day < ?1", [oldest])?;
        Ok(())
    }

    pub fn delete_all(&self) -> Result<()> {
        // VACUUM so deleted paths and names do not linger in the file.
        self.0.execute_batch(
            "DELETE FROM writes; DELETE FROM snoozed; DELETE FROM expected; DELETE FROM odd;
             DELETE FROM kept WHERE name NOT IN ('index_v2', 'sensitivity', 'exclusions'); VACUUM;",
        )
    }

    /// Something to have again after a restart. Unchanged values are not written.
    pub fn keep(&self, name: &str, value: &str) -> Result<()> {
        if self.kept(name)?.as_deref() != Some(value) {
            self.0
                .execute("INSERT OR REPLACE INTO kept VALUES(?1, ?2)", [name, value])?;
        }
        Ok(())
    }

    pub fn kept(&self, name: &str) -> Result<Option<String>> {
        self.0
            .query_row("SELECT value FROM kept WHERE name = ?1", [name], |r| r.get(0))
            .optional()
    }

    /// This day's writing was not normal for the app, unless the user says so.
    pub fn mark_odd(&self, app: &AppKey, day: u32) -> Result<()> {
        self.0.execute(
            "INSERT OR IGNORE INTO odd VALUES(?1, ?2, ?3)",
            params![publisher(app), app.program, day],
        )?;
        Ok(())
    }

    /// The days since `first` that were not normal for the app.
    pub fn odd_days(&self, app: &AppKey, first: u32) -> Result<Vec<u32>> {
        let mut query = self
            .0
            .prepare("SELECT day FROM odd WHERE publisher = ?1 AND program = ?2 AND day >= ?3")?;
        let days = query.query_map(params![publisher(app), app.program, first], |r| r.get(0))?;
        days.collect()
    }

    /// The user expects the app to write what it wrote on `day`: `bytes` when they answered, and the
    /// rest of that day too.
    pub fn set_expected(&self, app: &AppKey, day: u32, bytes: u64) -> Result<()> {
        let bytes = int(bytes.min(MOST_EXPECTED));
        self.0.execute(
            "INSERT OR REPLACE INTO expected VALUES(?1, ?2, ?3, ?4, ?4)",
            params![publisher(app), app.program, day, bytes],
        )?;
        self.0.execute(
            "DELETE FROM odd WHERE publisher = ?1 AND program = ?2 AND day = ?3",
            params![publisher(app), app.program, day],
        )?;
        self.settle_expected()
    }

    /// Raise what is expected to the totals of the days the user answered on, within reason.
    pub fn settle_expected(&self) -> Result<()> {
        self.0.execute(
            "UPDATE expected SET bytes = MIN(w.bytes, answered * ?1) FROM writes AS w
             WHERE w.publisher = expected.publisher AND w.program = expected.program
                 AND w.day = expected.day AND w.bytes > expected.bytes",
            [int(REALERT_MULTIPLE)],
        )?;
        Ok(())
    }

    /// Whether the user expects the app to write `today` bytes on `day`.
    pub fn is_expected(&self, app: &AppKey, day: u32, today: u64) -> Result<bool> {
        let bytes: Option<i64> = self
            .0
            .query_row(
                "SELECT IIF(day = ?3, answered, bytes) FROM expected WHERE publisher = ?1 AND program = ?2",
                params![publisher(app), app.program, day],
                |r| r.get(0),
            )
            .optional()?;
        Ok(bytes.is_some_and(|b| today < (b.max(0) as u64).saturating_mul(REALERT_MULTIPLE)))
    }

    pub fn snooze(&self, app: &AppKey, until_day: u32) -> Result<()> {
        self.0.execute(
            "INSERT OR REPLACE INTO snoozed VALUES(?1, ?2, ?3)",
            params![publisher(app), app.program, until_day],
        )?;
        Ok(())
    }

    pub fn is_snoozed(&self, app: &AppKey, day: u32) -> Result<bool> {
        let until: Option<u32> = self
            .0
            .query_row(
                "SELECT until_day FROM snoozed WHERE publisher = ?1 AND program = ?2",
                params![publisher(app), app.program],
                |r| r.get(0),
            )
            .optional()?;
        Ok(until.is_some_and(|until| day < until))
    }

    pub fn day_total(&self, app: &AppKey, day: u32) -> Result<u64> {
        let bytes: Option<i64> = self
            .0
            .query_row(
                "SELECT bytes FROM writes WHERE publisher = ?1 AND program = ?2 AND day = ?3",
                params![publisher(app), app.program, day],
                |r| r.get(0),
            )
            .optional()?;
        Ok(bytes.map_or(0, |b| b.max(0) as u64))
    }

    /// The first day from `since` onwards with anything recorded.
    pub fn first_day_since(&self, since: u32) -> Result<Option<u32>> {
        self.0
            .query_row("SELECT MIN(day) FROM writes WHERE day >= ?1", [since], |r| {
                r.get(0)
            })
    }

    /// Every app's total from `since` onwards.
    pub fn totals_since(&self, since: u32) -> Result<Vec<(AppKey, u64)>> {
        let mut query = self.0.prepare(
            "SELECT publisher, program, SUM(bytes) FROM writes WHERE day >= ?1 GROUP BY publisher, program",
        )?;
        let rows = query.query_map([since], |r| {
            let publisher: String = r.get(0)?;
            let app = AppKey {
                publisher: (!publisher.is_empty()).then_some(publisher),
                program: r.get(1)?,
            };
            Ok((app, r.get::<_, i64>(2)?.max(0) as u64))
        })?;
        rows.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> AppKey {
        AppKey {
            publisher: None,
            program: "a.exe".into(),
        }
    }
    fn store() -> Store {
        Store::open(std::path::Path::new(":memory:")).unwrap()
    }
    fn run(s: &Store, day: u32, bytes: Option<u64>) {
        if let Some(b) = bytes {
            s.add_day(&app(), day, b).unwrap();
        }
    }

    #[test]
    fn off_days_are_absent_not_zero() {
        let s = store();
        run(&s, 1, Some(5));
        run(&s, 3, None);
        assert_eq!(
            s.history(&app(), 4).unwrap(),
            vec![5],
            "a day without the app says nothing about it"
        );
    }
    #[test]
    fn days_before_an_app_appeared_are_not_its_history() {
        let s = store();
        run(&s, 1, None);
        run(&s, 2, Some(5));
        assert_eq!(s.history(&app(), 3).unwrap(), vec![5]);
    }
    #[test]
    fn saves_within_a_day_add_up() {
        let s = store();
        run(&s, 1, Some(5));
        run(&s, 1, Some(2));
        assert_eq!(s.history(&app(), 2).unwrap(), vec![7]);
    }
    #[test]
    fn prune_drops_older_than_90_days() {
        let s = store();
        run(&s, 1, Some(5));
        run(&s, 50, Some(6));
        s.prune(100).unwrap();
        assert_eq!(s.history(&app(), 101).unwrap(), vec![6]);
    }
    #[test]
    fn delete_all_empties() {
        let s = store();
        run(&s, 1, Some(5));
        s.set_expected(&app(), 1, 10).unwrap();
        s.mark_odd(&app(), 1).unwrap();
        s.delete_all().unwrap();
        assert!(s.history(&app(), 2).unwrap().is_empty());
        assert!(!s.is_expected(&app(), 2, 1).unwrap());
        run(&s, 1, Some(5));
        assert_eq!(s.history(&app(), 2).unwrap(), [5]);
    }
    #[test]
    fn expected_is_the_whole_day_and_realerts_at_three_times() {
        let s = store();
        run(&s, 1, Some(10));
        s.set_expected(&app(), 1, 10).unwrap();
        assert!(s.is_expected(&app(), 1, 29).unwrap());
        assert!(
            !s.is_expected(&app(), 1, 30).unwrap(),
            "the same day has a limit too"
        );
        run(&s, 1, Some(10));
        s.settle_expected().unwrap();
        assert!(s.is_expected(&app(), 2, 59).unwrap());
        assert!(!s.is_expected(&app(), 2, 60).unwrap());
    }
    #[test]
    fn a_runaway_day_does_not_become_what_is_expected() {
        let s = store();
        run(&s, 1, Some(10));
        s.set_expected(&app(), 1, 10).unwrap();
        for _ in 0..3 {
            run(&s, 1, Some(900));
            s.settle_expected().unwrap();
        }
        assert!(s.is_expected(&app(), 2, 89).unwrap());
        assert!(!s.is_expected(&app(), 2, 90).unwrap());
        run(&s, 1, Some(u64::MAX));
        s.set_expected(&app(), 1, u64::MAX).unwrap();
        s.settle_expected().unwrap();
        assert!(s.is_expected(&app(), 2, 1).unwrap());
    }
    #[test]
    fn a_day_with_an_unexplained_alert_is_not_normal() {
        let s = store();
        run(&s, 1, Some(5));
        run(&s, 2, Some(900));
        s.mark_odd(&app(), 2).unwrap();
        assert_eq!(s.history(&app(), 3).unwrap(), [5]);
        s.set_expected(&app(), 2, 900).unwrap();
        assert_eq!(s.history(&app(), 3).unwrap(), [5, 900]);
    }
    #[test]
    fn an_old_database_keeps_only_what_still_means_the_same() {
        let path = std::env::temp_dir().join(format!("ww-old-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        Connection::open(&path)
            .unwrap()
            .execute_batch(
                "CREATE TABLE days(day INTEGER PRIMARY KEY);
                 CREATE TABLE writes(publisher TEXT, program TEXT, day INTEGER, bytes INTEGER,
                     PRIMARY KEY(publisher, program, day));
                 CREATE TABLE mutes(publisher TEXT, program TEXT, accepted INTEGER, until_day INTEGER,
                     rewriting INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(publisher, program));
                 CREATE TABLE flags(name TEXT PRIMARY KEY);
                 CREATE TABLE kept(name TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO writes VALUES('', 'a.exe', 1, 5);
                 INSERT INTO mutes VALUES('', 'a.exe', 0, 8, 0), ('', 'b.exe', 99, NULL, 1);
                 INSERT INTO kept VALUES('alerts', '[]'), ('sensitivity', '1');",
            )
            .unwrap();
        for _ in 0..2 {
            let s = Store::open(&path).unwrap();
            assert!(s.history(&app(), 2).unwrap().is_empty());
            assert!(s.is_snoozed(&app(), 7).unwrap());
            assert_eq!(s.kept("alerts").unwrap(), None);
            assert_eq!(s.kept("sensitivity").unwrap().as_deref(), Some("1"));
            run(&s, 5, Some(7));
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(s.history(&app(), 6).unwrap(), [14], "later starts drop nothing");
        drop(s);
        std::fs::remove_file(&path).unwrap();
    }
    #[test]
    fn odd_days_are_pruned_with_the_rest() {
        let s = store();
        s.mark_odd(&app(), 1).unwrap();
        s.prune(100).unwrap();
        run(&s, 1, Some(5));
        assert_eq!(s.history(&app(), 101).unwrap(), [5]);
    }
    #[test]
    fn snooze_expires() {
        let s = store();
        s.snooze(&app(), 8).unwrap();
        assert!(s.is_snoozed(&app(), 7).unwrap());
        assert!(!s.is_snoozed(&app(), 8).unwrap());
    }
}
