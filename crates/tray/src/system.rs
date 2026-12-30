//! What the tray needs to know from Windows about itself and its service.
use std::{path::PathBuf, time::SystemTime};
use windows_sys::{
    Wdk::System::SystemServices::RtlGetVersion,
    Win32::System::{Services::*, SystemInformation::OSVERSIONINFOW},
};

pub fn windows_build() -> u32 {
    let mut info: OSVERSIONINFOW = unsafe { std::mem::zeroed() };
    info.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;
    unsafe { RtlGetVersion(&mut info) };
    info.dwBuildNumber
}

/// Why the service might not be answering: its exit code if it stopped, else its state.
/// `None` when it is not installed or cannot be asked.
pub fn service_state() -> Option<i32> {
    let name: Vec<u16> = "WearWarden".encode_utf16().chain([0]).collect();
    unsafe {
        let manager = OpenSCManagerW(std::ptr::null(), std::ptr::null(), SC_MANAGER_CONNECT);
        if manager.is_null() {
            return None;
        }
        let service = OpenServiceW(manager, name.as_ptr(), SERVICE_QUERY_STATUS);
        let mut status: SERVICE_STATUS = std::mem::zeroed();
        let asked = !service.is_null() && QueryServiceStatus(service, &mut status) != 0;
        if !service.is_null() {
            CloseServiceHandle(service);
        }
        CloseServiceHandle(manager);
        asked.then_some(match status.dwWin32ExitCode {
            0 => status.dwCurrentState as i32,
            code => code as i32,
        })
    }
}

/// This program's file as it was when it started.
pub struct Installed(Option<(PathBuf, SystemTime)>);

impl Installed {
    pub fn now() -> Self {
        let path = std::env::current_exe().ok();
        Self(path.and_then(|path| Some((path.clone(), std::fs::metadata(path).ok()?.modified().ok()?))))
    }

    /// Start the program that took this one's place, if one did.
    pub fn start_if_replaced(&self) -> bool {
        let Some((path, before)) = &self.0 else {
            return false;
        };
        let now = std::fs::metadata(path).and_then(|m| m.modified());
        now.is_ok_and(|now| now != *before) && std::process::Command::new(path).spawn().is_ok()
    }
}
