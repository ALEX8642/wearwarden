//! What the tray needs to know from Windows about itself and its service.
use std::{path::PathBuf, time::SystemTime};
use windows_sys::{
    Wdk::System::SystemServices::RtlGetVersion,
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_TIMEOUT},
        System::{
            Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD},
            Services::*,
            SystemInformation::OSVERSIONINFOW,
            Threading::{CreateMutexW, WaitForSingleObject},
        },
    },
};

/// Tells a tray that it takes over from one that is about to end.
pub const UPDATED: &str = "--updated";

pub struct Only(HANDLE);

impl Drop for Only {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// `None` if this user already has a tray on this desktop.
pub fn only_one(updated: bool) -> Option<Only> {
    let name: Vec<u16> = r"Local\WearWarden.Tray".encode_utf16().chain([0]).collect();
    unsafe {
        let only = Only(CreateMutexW(std::ptr::null(), 0, name.as_ptr()));
        let patience = if updated { 30_000 } else { 0 };
        // Two icons are better than none, so anything but a clear answer counts as the only one.
        let taken = !only.0.is_null() && WaitForSingleObject(only.0, patience) == WAIT_TIMEOUT;
        (!taken || updated).then_some(only)
    }
}

pub fn windows_build() -> u32 {
    let mut info: OSVERSIONINFOW = unsafe { std::mem::zeroed() };
    info.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;
    unsafe { RtlGetVersion(&mut info) };
    info.dwBuildNumber
}

/// The build and its update, such as 26300.10251.
pub fn windows_version() -> String {
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain([0]).collect() };
    let mut update = 0u32;
    let mut bytes = std::mem::size_of_val(&update) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").as_ptr(),
            wide("UBR").as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut update as *mut u32).cast(),
            &mut bytes,
        )
    };
    match status {
        0 => format!("{}.{update}", windows_build()),
        _ => windows_build().to_string(),
    }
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
        now.is_ok_and(|now| now != *before) && std::process::Command::new(path).arg(UPDATED).spawn().is_ok()
    }
}
