//! Opens each of the tray's windows with sample data, on a desktop nobody sees, and saves a
//! picture of it. usage: shots <folder>
#[cfg(windows)]
#[path = "../../../crates/tray/src/about.rs"]
mod about;
#[cfg(windows)]
#[allow(dead_code)]
#[path = "../../../crates/tray/src/app.rs"]
mod app;
/// Stands in for the service.
#[cfg(windows)]
mod client;
#[cfg(windows)]
#[path = "../../../crates/tray/src/dialog.rs"]
mod dialog;
#[cfg(windows)]
#[path = "../../../crates/tray/src/download.rs"]
mod download;
#[cfg(windows)]
#[path = "../../../crates/tray/src/form.rs"]
mod form;
#[cfg(windows)]
#[path = "../../../crates/tray/src/report_window.rs"]
mod report_window;
#[cfg(windows)]
#[path = "../../../crates/tray/src/send.rs"]
mod send;
#[cfg(windows)]
#[path = "../../../crates/tray/src/settings.rs"]
mod settings;
#[cfg(windows)]
mod shoot;
#[cfg(windows)]
#[path = "../../../crates/tray/src/system.rs"]
mod system;
#[cfg(windows)]
#[path = "../../../crates/tray/src/top_window.rs"]
mod top_window;

#[cfg(windows)]
fn main() {
    shoot::run();
}

#[cfg(not(windows))]
fn main() {}
