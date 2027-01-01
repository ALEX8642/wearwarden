//! Reports waiting to be sent, and copies of those that were. Each is one file the user can read.
use crate::{
    diag::Code,
    report::{self, Fault},
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const WAITING: usize = 20;
const KEPT: usize = 50;

pub struct Outbox(PathBuf);

impl Outbox {
    pub fn new(folder: &Path) -> Self {
        Self(folder.to_path_buf())
    }

    pub fn folder(&self) -> &Path {
        &self.0
    }

    pub fn add(&self, body: &[u8], now: u64) -> io::Result<PathBuf> {
        let dir = self.0.join("pending");
        fs::create_dir_all(&dir)?;
        // Padded so names sort by age; the suffix keeps two in one second apart, also from those kept.
        let name = (0..)
            .map(|n| format!("{now:012}-{n:03}.json"))
            .find(|name| {
                let used = |folder: &str| self.0.join(folder).join(name).exists();
                !["pending", "sent", "rejected"].into_iter().any(used)
            })
            .expect("unbounded");
        let path = dir.join(name);
        fs::write(&path, body)?;
        // Never the new one, which sorts first if the clock was set back.
        let mut others = files(&dir);
        others.retain(|p| *p != path);
        remove_oldest(&others, WAITING - 1);
        Ok(path)
    }

    /// Oldest first.
    pub fn pending(&self) -> Vec<PathBuf> {
        files(&self.0.join("pending"))
    }

    pub fn sent(&self, path: &Path) {
        self.keep(path, "sent");
    }

    /// The relay said no; sending it again would not change that.
    pub fn rejected(&self, path: &Path) {
        self.keep(path, "rejected");
    }

    fn keep(&self, path: &Path, folder: &str) {
        let dir = self.0.join(folder);
        let Some(name) = path.file_name() else { return };
        if fs::create_dir_all(&dir).is_err() || fs::rename(path, dir.join(name)).is_err() {
            let _ = fs::remove_file(path);
        }
        trim(&dir, KEPT);
    }

    /// Queue the automatic reports that are due, returning how many.
    /// Each fault comes with when it last happened.
    pub fn queue_auto(&self, version: &str, windows_build: u32, faults: &[(u64, Fault)], now: u64) -> usize {
        let record = self.0.join("auto-sent.json");
        let mut sent: Vec<(String, u64)> = fs::read(&record)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut queued = 0;
        for (last, fault) in faults {
            // A network that is down is not a bug, and could not be reported anyway.
            let key = report::key(version, fault);
            // Nothing new since it was last reported.
            let old = sent.iter().any(|(k, at)| *k == key && last <= at);
            if old
                || matches!(fault.code, Code::Download | Code::Send)
                || !report::due(&sent, version, fault, now)
            {
                continue;
            }
            // Adding more would push out one already counted as sent. It is due again next time.
            if self.pending().len() >= WAITING {
                break;
            }
            let body = serde_json::to_vec(&report::auto(version, windows_build, fault.clone()));
            if body.is_ok_and(|body| self.add(&body, now).is_ok()) {
                sent.retain(|(k, _)| *k != key);
                sent.push((key, now));
                queued += 1;
            }
        }
        if queued > 0 {
            let excess = sent.len().saturating_sub(200);
            sent.drain(..excess);
            let _ = fs::write(record, serde_json::to_vec(&sent).unwrap_or_default());
        }
        queued
    }
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    found.sort();
    found
}

fn trim(dir: &Path, keep: usize) {
    remove_oldest(&files(dir), keep);
}

fn remove_oldest(found: &[PathBuf], keep: usize) {
    for old in &found[..found.len().saturating_sub(keep)] {
        let _ = fs::remove_file(old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diag::Entry;
    use crate::report::Part;

    fn outbox(name: &str) -> Outbox {
        let dir = std::env::temp_dir().join(format!("ww-outbox-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Outbox::new(&dir)
    }

    fn fault(code: Code) -> Fault {
        Fault::new(
            Part::Service,
            &Entry {
                code,
                location: "crates/a.rs:1".into(),
                os_error: None,
                count: 1,
                first: 0,
                last: 0,
                version: String::new(),
            },
        )
    }

    #[test]
    fn a_report_waits_until_sent_then_is_kept() {
        let out = outbox("sent");
        let path = out.add(b"one", 5).unwrap();
        out.add(b"two", 5).unwrap();
        assert_eq!(out.pending().len(), 2);
        out.sent(&path);
        assert_eq!(out.pending().len(), 1);
        assert_eq!(fs::read_dir(out.folder().join("sent")).unwrap().count(), 1);
    }

    #[test]
    fn a_new_report_is_not_taken_for_one_that_was_refused() {
        let out = outbox("again");
        let first = out.add(b"one", 5).unwrap();
        out.rejected(&first);
        assert_ne!(out.add(b"two", 5).unwrap().file_name(), first.file_name());
    }
    #[test]
    fn only_so_many_wait() {
        let out = outbox("cap");
        for n in 0..25 {
            out.add(b"x", n).unwrap();
        }
        assert_eq!(out.pending().len(), 20);
        // The clock was set back.
        let new = out.add(b"new", 1).unwrap();
        assert!(new.exists());
        assert_eq!(out.pending().len(), 20);
    }

    #[test]
    fn automatic_reports_are_weekly_and_skip_network_failures() {
        let out = outbox("auto");
        let at = |last| {
            [
                (last, fault(Code::Trace)),
                (last, fault(Code::Download)),
                (last, fault(Code::Send)),
            ]
        };
        let week = 7 * 86_400;
        assert_eq!(out.queue_auto("0.1.0", 1, &at(90), 100), 1);
        assert_eq!(out.queue_auto("0.1.0", 1, &at(150), 200), 0);
        // A week on, an error that has not happened again is old news.
        assert_eq!(out.queue_auto("0.1.0", 1, &at(90), 100 + week), 0);
        assert_eq!(out.queue_auto("0.1.0", 1, &at(150), 100 + week), 1);
    }
    #[test]
    fn faults_that_do_not_fit_are_reported_later() {
        let out = outbox("many");
        let faults: Vec<_> = (0..25)
            .map(|n| {
                let mut f = fault(Code::Trace);
                f.location = format!("crates/a.rs:{n}");
                (90, f)
            })
            .collect();
        assert_eq!(out.queue_auto("0.1.0", 1, &faults, 100), 20);
        for path in out.pending() {
            out.sent(&path);
        }
        assert_eq!(out.queue_auto("0.1.0", 1, &faults, 200), 5);
    }
}
