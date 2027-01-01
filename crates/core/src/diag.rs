//! What went wrong, kept small: one entry per kind of failure with a count, never free text.
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

const KINDS: usize = 200;
const HOUR: u64 = 3600;
const DEBUG_BYTES: u64 = 1_000_000;
const TRIES: usize = 3;

/// Every kind of failure. The text form is what reports carry, so it must not change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Code {
    Panic,
    UncleanStop,
    Trace,
    Pipe,
    Save,
    History,
    Update,
    Config,
    #[serde(rename = "data-folder")]
    Folder,
    ServiceUnreachable,
    Download,
    Settings,
    Notify,
    Send,
}

impl Code {
    pub const ALL: [Code; 14] = [
        Code::Panic,
        Code::UncleanStop,
        Code::Trace,
        Code::Pipe,
        Code::Save,
        Code::History,
        Code::Update,
        Code::Config,
        Code::Folder,
        Code::ServiceUnreachable,
        Code::Download,
        Code::Settings,
        Code::Notify,
        Code::Send,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Code::Panic => "panic",
            Code::UncleanStop => "unclean-stop",
            Code::Trace => "trace",
            Code::Pipe => "pipe",
            Code::Save => "save",
            Code::History => "history",
            Code::Update => "update",
            Code::Config => "config",
            Code::Folder => "data-folder",
            Code::ServiceUnreachable => "service-unreachable",
            Code::Download => "download",
            Code::Settings => "settings",
            Code::Notify => "notify",
            Code::Send => "send",
        }
    }
}

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// One kind of failure: a code at a place in our source. Times are seconds since 1970.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub code: Code,
    pub location: String,
    pub os_error: Option<i32>,
    pub count: u32,
    pub first: u64,
    pub last: u64,
    /// The version of WearWarden it happened in. Empty before 0.6.1.
    #[serde(default)]
    pub version: String,
}

pub struct Errors {
    path: PathBuf,
    entries: Vec<Entry>,
    written: u64,
    dirty: bool,
}

impl Errors {
    /// A missing or damaged file starts empty. Errors of another version are left out: a report would
    /// blame this one for them.
    pub fn open(path: &Path) -> Self {
        let mut entries: Vec<Entry> = fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        entries.retain(|e| e.version == VERSION);
        Self {
            path: path.to_path_buf(),
            entries,
            written: 0,
            dirty: false,
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn record(&mut self, code: Code, location: &str, os_error: Option<i32>, now: u64) {
        self.dirty = true;
        let same = |e: &&mut Entry| e.code == code && e.location == location && e.os_error == os_error;
        if let Some(entry) = self.entries.iter_mut().find(same) {
            entry.count = entry.count.saturating_add(1);
            entry.last = now;
            return;
        }
        if self.entries.len() >= KINDS {
            if let Some(oldest) = (0..self.entries.len()).min_by_key(|i| self.entries[*i].last) {
                self.entries.remove(oldest);
            }
        }
        self.entries.push(Entry {
            code,
            location: location.to_string(),
            os_error,
            count: 1,
            first: now,
            last: now,
            version: VERSION.into(),
        });
        self.written = now;
        self.flush();
    }

    /// Write repeats at most hourly, so a failure in a loop does not wear the drive.
    pub fn flush_due(&mut self, now: u64) {
        if self.dirty && now.saturating_sub(self.written) >= HOUR {
            self.written = now;
            self.flush();
        }
    }

    /// Failing to write is not itself recorded: that would loop. The entries stay in memory.
    pub fn flush(&mut self) {
        if let Ok(json) = serde_json::to_vec(&self.entries) {
            self.dirty = fs::write(&self.path, json).is_err();
        }
    }
}

/// Detail for debug mode. A line is a fixed text and a number, so it cannot hold a path or a name.
pub struct DebugLog(PathBuf);

impl DebugLog {
    pub fn new(path: &Path) -> Self {
        Self(path.to_path_buf())
    }

    pub fn line(&self, event: &'static str, n: u64, now: u64) {
        let line = format!("{now} {event} {n}\n");
        let size = fs::metadata(&self.0).map_or(0, |m| m.len());
        if size + line.len() as u64 > DEBUG_BYTES {
            let _ = fs::rename(&self.0, self.0.with_extension("log.old"));
        }
        let file = fs::OpenOptions::new().create(true).append(true).open(&self.0);
        if let Ok(mut file) = file {
            let _ = io::Write::write_all(&mut file, line.as_bytes());
        }
    }

    /// The newest whole lines, at most `max` bytes.
    pub fn tail(&self, max: usize) -> String {
        let text = fs::read_to_string(&self.0).unwrap_or_default();
        let mut start = text.len().saturating_sub(max);
        while !text.is_char_boundary(start) {
            start += 1;
        }
        if start > 0 && text.as_bytes()[start - 1] != b'\n' {
            start += text[start..].find('\n').map_or(text.len() - start, |at| at + 1);
        }
        text[start..].to_string()
    }
}

/// Whether a failed part is worth starting again.
#[derive(Debug, Default)]
pub struct Restarts(Vec<u64>);

impl Restarts {
    pub fn failed(&mut self, now: u64) -> bool {
        self.0.retain(|at| now.saturating_sub(*at) < HOUR);
        self.0.push(now);
        self.0.len() < TRIES
    }
}

/// A place in our own source. Anything else is just "dependency": its path holds a user folder.
pub fn location(file: &str, line: u32) -> String {
    let file = file.replace('\\', "/");
    let ours = ["crates/core/", "crates/service/", "crates/tray/"]
        .iter()
        .find_map(|c| file.find(c));
    match ours {
        Some(at) if !file.contains("/registry/") && !file.contains(".cargo") => {
            format!("{}:{line}", &file[at..])
        }
        _ => "dependency".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ww-diag-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn saved(path: &Path) -> Vec<Entry> {
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn repeats_are_counted_not_appended() {
        let mut errors = Errors::open(&dir("repeat").join("errors.json"));
        for now in [10, 20, 30] {
            errors.record(Code::Trace, "a.rs:1", Some(5), now);
        }
        let entry = &errors.entries()[0];
        assert_eq!(errors.entries().len(), 1);
        assert_eq!((entry.count, entry.first, entry.last), (3, 10, 30));
    }

    #[test]
    fn a_new_kind_is_written_at_once_and_a_repeat_at_most_hourly() {
        let path = dir("hourly").join("errors.json");
        let mut errors = Errors::open(&path);
        errors.record(Code::Trace, "a.rs:1", None, 100);
        assert_eq!(saved(&path)[0].count, 1);
        errors.record(Code::Trace, "a.rs:1", None, 200);
        errors.flush_due(3000);
        assert_eq!(saved(&path)[0].count, 1);
        errors.flush_due(3700);
        assert_eq!(saved(&path)[0].count, 2);
    }

    #[test]
    fn only_the_newest_200_kinds_are_kept() {
        let mut errors = Errors::open(&dir("cap").join("errors.json"));
        for n in 0..205u32 {
            errors.record(Code::Panic, &format!("a.rs:{n}"), None, n.into());
        }
        assert_eq!(errors.entries().len(), 200);
        assert_eq!(errors.entries()[0].location, "a.rs:5");
    }

    #[test]
    fn an_update_leaves_the_errors_of_the_old_version_behind() {
        let path = dir("update").join("errors.json");
        Errors::open(&path).record(Code::Update, "a.rs:1", None, 100);
        assert_eq!(Errors::open(&path).entries().len(), 1, "a restart keeps them");
        let old = fs::read_to_string(&path).unwrap();
        fs::write(&path, old.replace(env!("CARGO_PKG_VERSION"), "0.0.1")).unwrap();
        assert!(Errors::open(&path).entries().is_empty());
        // Before 0.6.1 they did not say which version they were from.
        let bare = r#"[{"code":"update","location":"a.rs:1","os_error":null,"count":1,"first":1,"last":1}]"#;
        fs::write(&path, bare).unwrap();
        assert!(Errors::open(&path).entries().is_empty());
    }

    #[test]
    fn a_damaged_or_unwritable_file_is_not_fatal() {
        let path = dir("damaged").join("errors.json");
        fs::write(&path, "{not json").unwrap();
        assert!(Errors::open(&path).entries().is_empty());
        let folder = dir("unwritable").join("errors.json");
        fs::create_dir_all(&folder).unwrap();
        let mut errors = Errors::open(&folder);
        errors.record(Code::Save, "a.rs:1", None, 1);
        errors.flush();
        assert_eq!(errors.entries().len(), 1);
    }

    #[test]
    fn the_debug_log_rotates_and_tails() {
        let path = dir("debug").join("debug.log");
        let log = DebugLog::new(&path);
        log.line("tick", 1, 5);
        assert_eq!(log.tail(100), "5 tick 1\n");
        for n in 0..90_000 {
            log.line("tick", n, 1_700_000_000);
        }
        assert!(fs::metadata(&path).unwrap().len() <= 1_000_000);
        assert!(path.with_extension("log.old").exists());
        assert!(log.tail(50).len() <= 50);
    }

    #[test]
    fn a_third_failure_within_an_hour_gives_up() {
        let mut restarts = Restarts::default();
        assert!(restarts.failed(0));
        assert!(restarts.failed(10));
        assert!(!restarts.failed(20));
        let mut spread = Restarts::default();
        assert!([0, 4000, 8000, 12000].into_iter().all(|t| spread.failed(t)));
    }

    #[test]
    fn a_location_never_carries_a_builders_folder() {
        assert_eq!(
            location(r"crates\service\src\app.rs", 7),
            "crates/service/src/app.rs:7"
        );
        assert_eq!(
            location(r"C:\Users\al\wearwarden\crates\core\src\a.rs", 2),
            "crates/core/src/a.rs:2"
        );
        assert_eq!(
            location(r"C:\Users\al\.cargo\registry\src\x\ureq\src\lib.rs", 9),
            "dependency"
        );
        // A dependency may have a `crates` folder of its own.
        assert_eq!(
            location("/home/al/.cargo/registry/src/x/rg/crates/core/lib.rs", 1),
            "dependency"
        );
    }
}
