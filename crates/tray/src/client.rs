//! One request to the service, one reply.
use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    ptr,
};
use wearwarden_core::protocol::{read_message, write_message, Request, Response};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{Authorization::*, *},
    Storage::FileSystem::SECURITY_IDENTIFICATION,
};

const PIPE: &str = r"\\.\pipe\wearwarden";
/// Matches the access the service grants: read and write, not creating instances.
const ACCESS: u32 = 0x0012_019B;

/// Whether SYSTEM or an administrator made this pipe. Anyone can take the name while the service
/// is down, but not give their pipe such an owner.
fn made_by_admin(pipe: &File) -> bool {
    unsafe {
        let (mut owner, mut descriptor) = (ptr::null_mut(), ptr::null_mut());
        let status = GetSecurityInfo(
            pipe.as_raw_handle().cast(),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut descriptor,
        );
        if status != 0 {
            return false;
        }
        let trusted = [WinLocalSystemSid, WinBuiltinAdministratorsSid];
        let ok = trusted.into_iter().any(|who| IsWellKnownSid(owner, who) != 0);
        LocalFree(descriptor);
        ok
    }
}

pub fn ask(request: &Request) -> io::Result<Response> {
    ask_at(PIPE, request)
}

pub fn ask_at(name: &str, request: &Request) -> io::Result<Response> {
    // The pipe serves one client at a time, so a busy moment is worth a retry.
    let mut last = io::Error::other("unreachable");
    for _ in 0..5 {
        // The other end may learn who is asking, but not act as them.
        let opened = OpenOptions::new()
            .access_mode(ACCESS)
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(name);
        match opened {
            Ok(mut pipe) => {
                if !made_by_admin(&pipe) {
                    return Err(io::ErrorKind::PermissionDenied.into());
                }
                write_message(&mut pipe, request)?;
                return read_message(&mut pipe);
            }
            Err(e) => last = e,
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Err(last)
}
