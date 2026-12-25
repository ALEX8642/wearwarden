#[cfg(windows)]
mod handles;
#[cfg(windows)]
mod sample_win;
#[cfg(windows)]
mod signer;
#[cfg(windows)]
mod trace;
#[cfg(windows)]
mod util;

#[cfg(windows)]
fn main() {}

#[cfg(not(windows))]
fn main() {
    eprintln!("WearWarden's service runs on Windows only.");
}
