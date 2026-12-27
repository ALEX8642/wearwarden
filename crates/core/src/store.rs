use crate::sample::AppKey;
use rusqlite::{params, Connection, OptionalExtension, Result};
use std::path::Path;

pub const KEEP_DAYS: u32 = 90;
const REALERT_MULTIPLE: u64 = 3;
const COUNTS_FILES: &str = "counts_files";

/// Local history. Days count from 1970 in local time. Unsigned apps have publisher ''.
pub struct Store(Connection);

fn publisher(app: &AppKey) -> &str {
    app.publisher.as_deref().unwrap_or("")
}

fn int(bytes: u64) -> i64 {
    i64::try_from(bytes).unwrap_or(i64::MAX)
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS days(day INTEGER PRIMARY KEY);
             CREATE TABLE IF NOT EXISTS writes(publisher TEXT, program TEXT, day INTEGER, bytes INTEGER,
                 PRIMARY KEY(publisher, program, day));
             CREATE TABLE IF NOT EXISTS mutes(publisher TEXT, program TEXT, accepted INTEGER,
                 until_day INTEGER, rewriting INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(publisher, program));
             CREATE TABLE IF NOT EXISTS expected(publisher TEXT, program TEXT, bytes INTEGER,
                 day INTEGER, PRIMARY KEY(publisher, program));
             CREATE TABLE IF NOT EXISTS odd(publisher TEXT, program TEXT, day INTEGER,
                 PRIMARY KEY(publisher, program, day));
             CREATE TABLE IF NOT EXISTS flags(name TEXT PRIMARY KEY);
             CREATE TABLE IF NOT EXISTS kept(name TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )?;
        let store = Self(db);
        if !store.has_flag(COUNTS_FILES)? {
            // Older versions counted network traffic too, so their totals are not comparable.
            store.atomically(|s| {
                s.0.execute("DELETE FROM writes", [])?;
                s.set_flag(COUNTS_FILES)
            })?;
        }
        Ok(store)
    }

    pub fn mark_running(&self, day: u32) -> Result<()> {
        self.0.execute("INSERT OR IGNORE INTO days VALUES(?1)", [day])?;
        Ok(())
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
        self.0.execute("DELETE FROM days WHERE day < ?1", [oldest])?;
        self.0.execute("DELETE FROM writes WHERE day < ?1", [oldest])?;
        self.0.execute("DELETE FROM odd WHERE day < ?1", [oldest])?;
        Ok(())
    }

    pub fn delete_all(&self) -> Result<()> {
        // VACUUM so deleted paths and names do not linger in the file.
        self.0.execute_batch(
            "DELETE FROM days; DELETE FROM writes; DELETE FROM mutes; DELETE FROM expected; DELETE FROM odd;
                 DELETE FROM kept WHERE name IN ('alerts', 'rewriting', 'expected_files'); VACUUM;",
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

    /// The user expects the app to write what it wrote on `day`: at least `bytes`, and the rest of
    /// that day too.
    pub fn set_expected(&self, app: &AppKey, day: u32, bytes: u64) -> Result<()> {
        self.0.execute(
            "INSERT OR REPLACE INTO expected VALUES(?1, ?2, ?3, ?4)",
            params![publisher(app), app.program, int(bytes), day],
        )?;
        self.0.execute(
            "DELETE FROM odd WHERE publisher = ?1 AND program = ?2 AND day = ?3",
            params![publisher(app), app.program, day],
        )?;
        self.settle_expected()
    }

    /// Raise what is expected to the totals of the days the user answered on.
    pub fn settle_expected(&self) -> Result<()> {
        self.0.execute(
            "UPDATE expected SET bytes = w.bytes FROM writes AS w
             WHERE w.publisher = expected.publisher AND w.program = expected.program
                 AND w.day = expected.day AND w.bytes > expected.bytes",
            [],
        )?;
        Ok(())
    }

    /// Whether the user expects the app to write `today` bytes on `day`.
    pub fn is_expected(&self, app: &AppKey, day: u32, today: u64) -> Result<bool> {
        let row: Option<(i64, u32)> = self
            .0
            .query_row(
                "SELECT bytes, day FROM expected WHERE publisher = ?1 AND program = ?2",
                params![publisher(app), app.program],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.is_some_and(|(bytes, answered)| {
            day == answered || today < (bytes.max(0) as u64).saturating_mul(REALERT_MULTIPLE)
        }))
    }

    pub fn snooze(&self, app: &AppKey, until_day: u32) -> Result<()> {
        self.0.execute(
            "INSERT INTO mutes VALUES(?1, ?2, 0, ?3, 0)
             ON CONFLICT(publisher, program) DO UPDATE SET until_day = excluded.until_day",
            params![publisher(app), app.program, until_day],
        )?;
        Ok(())
    }

    pub fn is_snoozed(&self, app: &AppKey, day: u32) -> Result<bool> {
        let until: Option<u32> = self
            .0
            .query_row(
                "SELECT until_day FROM mutes WHERE publisher = ?1 AND program = ?2",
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

    pub fn has_flag(&self, name: &str) -> Result<bool> {
        let found: Option<u8> = self
            .0
            .query_row("SELECT 1 FROM flags WHERE name = ?1", [name], |r| r.get(0))
            .optional()?;
        Ok(found.is_some())
    }

    pub fn set_flag(&self, name: &str) -> Result<()> {
        self.0.execute("INSERT OR IGNORE INTO flags VALUES(?1)", [name])?;
        Ok(())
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
        s.mark_running(day).unwrap();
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
        assert!(s.is_expected(&app(), 1, u64::MAX).unwrap(), "the same day");
        run(&s, 1, Some(10));
        s.settle_expected().unwrap();
        assert!(s.is_expected(&app(), 2, 59).unwrap());
        assert!(!s.is_expected(&app(), 2, 60).unwrap());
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
    fn totals_from_versions_that_counted_everything_are_dropped_once() {
        let path = std::env::temp_dir().join(format!("ww-old-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let s = Store::open(&path).unwrap();
        run(&s, 1, Some(5));
        s.0.execute("DELETE FROM flags", []).unwrap();
        s.snooze(&app(), 8).unwrap();
        drop(s);
        let s = Store::open(&path).unwrap();
        assert!(s.history(&app(), 2).unwrap().is_empty());
        assert!(s.is_snoozed(&app(), 7).unwrap(), "choices stay");
        run(&s, 1, Some(5));
        drop(s);
        let s = Store::open(&path).unwrap();
        assert_eq!(s.history(&app(), 2).unwrap(), [5]);
        drop(s);
        std::fs::remove_file(&path).unwrap();
    }
    #[test]
    fn snooze_expires() {
        let s = store();
        s.snooze(&app(), 8).unwrap();
        assert!(s.is_snoozed(&app(), 7).unwrap());
        assert!(!s.is_snoozed(&app(), 8).unwrap());
    }
}
