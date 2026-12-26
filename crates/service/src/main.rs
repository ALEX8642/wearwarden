#[cfg(windows)]
mod app;
#[cfg(windows)]
mod config;
#[cfg(windows)]
mod defaults;
#[cfg(windows)]
mod drive_win;
#[cfg(windows)]
mod handles;
#[cfg(windows)]
mod pipe;
#[cfg(windows)]
mod prepare;
#[cfg(windows)]
mod sample_win;
#[cfg(windows)]
mod secure;
#[cfg(windows)]
mod signer;
#[cfg(windows)]
mod trace;
#[cfg(windows)]
mod util;

#[cfg(windows)]
fn main() {
    if let Err(e) = app::run(std::env::args().skip(1).collect()) {
        eprintln!("wearwarden-service: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("WearWarden's service runs on Windows only.");
}
