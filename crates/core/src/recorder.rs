//! The process's one record of what failed, and keeping its parts alive.
use crate::{
    diag::{location, Code, DebugLog, Entry, Errors, Restarts},
    report::Working,
};
use std::{
    fs,
    panic::{self, AssertUnwindSafe, Location},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};

const DAY: u64 = 86_400;

struct Recorder {
    errors: Errors,
    log: DebugLog,
    marker: PathBuf,
    debug_until: u64,
    parts: Vec<Working>,
}

static RECORDER: Mutex<Option<Recorder>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Recorder>> {
    RECORDER.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Begin recording into `dir`. A marker left behind means the last run did not stop cleanly.
pub fn start(dir: &Path, watch_unclean: bool) {
    let marker = dir.join("running");
    let unclean = watch_unclean && marker.exists();
    if watch_unclean {
        let _ = fs::write(&marker, []);
    }
    let mut errors = Errors::open(&dir.join("errors.json"));
    if unclean {
        errors.record(Code::UncleanStop, "start", None, now());
    }
    *lock() = Some(Recorder {
        errors,
        log: DebugLog::new(&dir.join("debug.log")),
        marker,
        debug_until: 0,
        parts: Vec::new(),
    });
}

pub fn stop() {
    if let Some(r) = lock().as_mut() {
        r.errors.flush();
        let _ = fs::remove_file(&r.marker);
    }
}

/// Record a failure at the caller's line.
#[track_caller]
pub fn fault(code: Code, os_error: Option<i32>) {
    let at = Location::caller();
    let at = location(at.file(), at.line());
    if let Some(r) = lock().as_mut() {
        r.errors.record(code, &at, os_error, now());
    }
}

pub fn flush_due() {
    if let Some(r) = lock().as_mut() {
        r.errors.flush_due(now());
    }
}

pub fn set_debug(on: bool) {
    if let Some(r) = lock().as_mut() {
        r.debug_until = if on { now() + DAY } else { 0 };
    }
}

pub fn debug(event: &'static str, n: u64) {
    if let Some(r) = lock().as_ref().filter(|r| now() < r.debug_until) {
        r.log.line(event, n, now());
    }
}

/// The newest debug lines, only while debug mode is on.
pub fn debug_tail(max: usize) -> Option<String> {
    lock()
        .as_ref()
        .filter(|r| now() < r.debug_until)
        .map(|r| r.log.tail(max))
}

pub fn errors() -> Vec<Entry> {
    lock()
        .as_ref()
        .map_or_else(Vec::new, |r| r.errors.entries().to_vec())
}

pub fn parts() -> Vec<Working> {
    lock().as_ref().map_or_else(Vec::new, |r| r.parts.clone())
}

pub fn set_working(name: &str, ok: bool) {
    if let Some(r) = lock().as_mut() {
        match r.parts.iter_mut().find(|p| p.name == name) {
            Some(part) => part.ok = ok,
            None => r.parts.push(Working {
                name: name.to_string(),
                ok,
            }),
        }
    }
}

/// Record panics by where they happened. The message is dropped: it can hold anything.
pub fn install_panic_hook() {
    panic::set_hook(Box::new(|info| {
        let at = info
            .location()
            .map_or_else(|| "unknown".into(), |l| location(l.file(), l.line()));
        // The panic may be inside the recorder: never wait for it.
        if let Ok(mut recorder) = RECORDER.try_lock() {
            if let Some(r) = recorder.as_mut() {
                r.errors.record(Code::Panic, &at, None, now());
            }
        }
    }));
}

/// Run a part that should never end. Start it again if it does, until it has failed too often.
pub fn supervise(name: &str, mut work: impl FnMut()) {
    let mut restarts = Restarts::default();
    set_working(name, true);
    loop {
        let ended = panic::catch_unwind(AssertUnwindSafe(&mut work));
        debug("worker ended", u64::from(ended.is_err()));
        if !restarts.failed(now()) {
            break;
        }
    }
    set_working(name, false);
}

#[cfg(test)]
mod tests {
    use super::*;

    // One test: the recorder is one per process.
    #[test]
    fn faults_panics_restarts_debug_and_unclean_stops() {
        let dir = std::env::temp_dir().join(format!("ww-recorder-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        fault(Code::Save, None); // before start: ignored, not a crash
        start(&dir, true);
        assert!(errors().is_empty());

        fault(Code::Trace, Some(5));
        assert!(errors()[0].location.starts_with("crates/core/src/recorder.rs:"));

        debug("tick", 1);
        assert_eq!(debug_tail(100), None);
        set_debug(true);
        debug("tick", 2);
        assert!(debug_tail(100).unwrap().ends_with(" tick 2\n"));
        set_debug(false);
        assert_eq!(debug_tail(100), None);

        install_panic_hook();
        let mut runs = 0;
        supervise("pipe", || {
            runs += 1;
            panic!("secret C:\\Users\\al\\x");
        });
        assert_eq!(runs, 3);
        assert_eq!(
            parts(),
            vec![Working {
                name: "pipe".into(),
                ok: false
            }]
        );
        let panic = errors().into_iter().find(|e| e.code == Code::Panic).unwrap();
        assert_eq!(panic.count, 3);
        assert!(panic.location.starts_with("crates/core/src/recorder.rs:"));
        let _ = panic::take_hook();

        // The tray is killed at every log off, so it does not look for unclean stops.
        start(&dir, false);
        assert!(!errors().iter().any(|e| e.code == Code::UncleanStop));
        // Started again without stopping first.
        start(&dir, true);
        assert!(errors().iter().any(|e| e.code == Code::UncleanStop));
        stop();
        start(&dir, true);
        let unclean = errors()
            .into_iter()
            .find(|e| e.code == Code::UncleanStop)
            .unwrap();
        assert_eq!(unclean.count, 1);
        stop();
    }
}
