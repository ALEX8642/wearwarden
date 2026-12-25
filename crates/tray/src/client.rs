//! One request to the service, one reply.
use std::{fs::OpenOptions, io, os::windows::fs::OpenOptionsExt};
use wearwarden_core::protocol::{read_message, write_message, Request, Response};

const PIPE: &str = r"\\.\pipe\wearwarden";
/// Matches the access the service grants: read and write, not creating instances.
const ACCESS: u32 = 0x0012_019B;

pub fn ask(request: &Request) -> io::Result<Response> {
    // The pipe serves one client at a time, so a busy moment is worth a retry.
    let mut last = io::Error::other("unreachable");
    for _ in 0..5 {
        match OpenOptions::new().access_mode(ACCESS).open(PIPE) {
            Ok(mut pipe) => {
                write_message(&mut pipe, request)?;
                return read_message(&mut pipe);
            }
            Err(e) => last = e,
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Err(last)
}
