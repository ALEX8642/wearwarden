//! The local pipe the tray talks through. Remote clients are refused, and only SYSTEM, admins and
//! the installing user may open it. Each connection carries one request and one reply.
use crate::util::{wide, Handle};
use std::{
    fs::File,
    io,
    mem::{self, ManuallyDrop},
    os::windows::io::FromRawHandle,
    ptr,
};
use wearwarden_core::protocol::{read_message, write_message, Request, Response};
use windows_sys::Win32::{
    Foundation::{GetLastError, LocalFree, ERROR_PIPE_CONNECTED},
    Security::{Authorization::*, SECURITY_ATTRIBUTES},
    Storage::FileSystem::{FlushFileBuffers, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX},
    System::Pipes::*,
};

pub const NAME: &str = r"\\.\pipe\wearwarden";
/// Read and write, without the right to create another instance of the pipe.
pub const CLIENT_ACCESS: u32 = 0x0012_019B;

fn security_descriptor(user_sid: &str) -> String {
    let mut sddl = String::from("D:P(A;;GA;;;SY)(A;;GA;;;BA)");
    // Only a well-formed SID goes in, so the config cannot widen access by injection.
    let is_sid =
        user_sid.starts_with("S-1-") && user_sid.chars().all(|c| c.is_ascii_digit() || "S-".contains(c));
    if is_sid {
        sddl += &format!("(A;;{CLIENT_ACCESS:#x};;;{user_sid})");
    }
    sddl
}

/// Answer requests on `name` until the process ends.
pub fn serve(name: &str, user_sid: &str, mut answer: impl FnMut(Request) -> Response) -> io::Result<()> {
    let name = wide(name);
    let pipe = unsafe {
        let mut descriptor = ptr::null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            wide(security_descriptor(user_sid)).as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            ptr::null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let handle = CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            65536,
            65536,
            0,
            &attributes,
        );
        let error = io::Error::last_os_error();
        LocalFree(descriptor);
        Handle::new(handle).ok_or(error)?
    };
    // The File borrows the handle; `pipe` closes it.
    let mut stream = ManuallyDrop::new(unsafe { File::from_raw_handle(pipe.0.cast()) });
    loop {
        let connected = unsafe { ConnectNamedPipe(pipe.0, ptr::null_mut()) } != 0
            || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        if connected {
            // A bad or vanished client only loses its own reply.
            if let Ok(request) = read_message::<Request>(&mut *stream) {
                if write_message(&mut *stream, &answer(request)).is_ok() {
                    unsafe { FlushFileBuffers(pipe.0) };
                }
            }
        }
        unsafe { DisconnectNamedPipe(pipe.0) };
    }
}

/// The tray's own client, so these tests cover both ends.
#[cfg(test)]
#[path = "../../tray/src/client.rs"]
#[allow(dead_code)]
mod client;

#[cfg(test)]
mod tests {
    use super::*;
    use std::{thread, time::Duration};

    #[test]
    fn a_request_gets_its_reply_and_the_pipe_serves_again() {
        let name = format!(r"\\.\pipe\wearwarden-test-{}", std::process::id());
        let server = name.clone();
        thread::spawn(move || serve(&server, "", |r| Response::Error(format!("{r:?}"))).unwrap());
        thread::sleep(Duration::from_millis(300));
        for id in [1, 2] {
            let reply = client::ask_at(&name, &Request::Snooze(id)).unwrap();
            assert_eq!(reply, Response::Error(format!("Snooze({id})")));
        }
    }
    #[test]
    fn a_crafted_sid_cannot_add_rules() {
        assert_eq!(
            security_descriptor("S-1-1-0)(A;;GA;;;WD"),
            "D:P(A;;GA;;;SY)(A;;GA;;;BA)"
        );
        assert!(security_descriptor("S-1-5-21-7").ends_with("(A;;0x12019b;;;S-1-5-21-7)"));
    }
    /// A pipe any program could make: owned by the user running it.
    fn squat(name: &str) -> Handle {
        let who = std::process::Command::new("whoami")
            .args(["/user", "/fo", "csv", "/nh"])
            .output()
            .unwrap();
        let who = String::from_utf8_lossy(&who.stdout).into_owned();
        let sid = who.trim().trim_matches('"').rsplit('"').next().unwrap();
        unsafe {
            let mut descriptor = ptr::null_mut();
            let sddl = wide(format!("O:{sid}D:P(A;;GA;;;WD)"));
            let ok = ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut(),
            );
            assert_ne!(ok, 0, "{sid}");
            let attributes = SECURITY_ATTRIBUTES {
                nLength: mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            };
            let pipe = CreateNamedPipeW(
                wide(name).as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_WAIT,
                1,
                65536,
                65536,
                0,
                &attributes,
            );
            LocalFree(descriptor);
            Handle::new(pipe).unwrap()
        }
    }
    #[test]
    fn the_tray_tells_a_strangers_pipe_nothing() {
        let name = format!(r"\\.\pipe\wearwarden-squat-{}", std::process::id());
        let pipe = squat(&name);
        let asked = thread::spawn(move || client::ask_at(&name, &Request::GetTop));
        thread::sleep(Duration::from_secs(1));
        let mut waiting = 0;
        unsafe {
            PeekNamedPipe(
                pipe.0,
                ptr::null_mut(),
                0,
                ptr::null_mut(),
                &mut waiting,
                ptr::null_mut(),
            );
        }
        drop(pipe);
        let error = asked.join().unwrap().unwrap_err();
        assert_eq!((waiting, error.kind()), (0, io::ErrorKind::PermissionDenied));
    }
}
