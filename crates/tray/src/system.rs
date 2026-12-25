//! The two facts a report needs from Windows.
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
