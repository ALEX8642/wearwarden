#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod about;
#[cfg(windows)]
mod app;
#[cfg(windows)]
mod client;
#[cfg(windows)]
mod dialog;
#[cfg(windows)]
mod download;
#[cfg(windows)]
mod form;
#[cfg(windows)]
mod report_window;
#[cfg(windows)]
mod send;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod system;
#[cfg(windows)]
mod top_window;

#[cfg(windows)]
use wearwarden_core::recorder;

#[cfg(windows)]
fn main() {
    let _ = std::fs::create_dir_all(settings::folder());
    recorder::start(&settings::folder(), false);
    recorder::install_panic_hook();
    // Held until this program ends.
    let Some(_only) = system::only_one(std::env::args().any(|a| a == system::UPDATED)) else {
        return app::show_running(false);
    };
    app::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("WearWarden's tray app runs on Windows only.");
}
