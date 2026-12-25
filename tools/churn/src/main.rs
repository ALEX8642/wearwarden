//! Test counter, not part of the app: watch every file write and total the waste, to learn what
//! doing this all day costs and what normal programs produce.
//! usage (elevated): churn <log file> <hours>
#[cfg(windows)]
#[path = "../../../crates/service/src/handles.rs"]
mod handles;
#[cfg(windows)]
#[path = "../../../crates/service/src/util.rs"]
#[allow(dead_code)]
mod util;
#[cfg(windows)]
mod watch;

#[cfg(windows)]
fn main() {
    watch::run();
}

#[cfg(not(windows))]
fn main() {}
