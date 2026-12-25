#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod client;
#[cfg(windows)]
mod dialog;
#[cfg(windows)]
mod download;
#[cfg(windows)]
mod settings;

#[cfg(windows)]
fn main() {
    app::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("WearWarden's tray app runs on Windows only.");
}
