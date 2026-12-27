//! Which program a process is.
use crate::util::{from_wide, Handle};
use std::mem;
use windows_sys::Win32::{Foundation::FILETIME, System::Threading::*};

/// A process as it was when first seen writing. Windows reuses ids, so `started` tells it apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    pub started: u64,
    pub image: String,
}

/// `None` for Windows' own "System" process, and for one that has already ended.
pub fn process(pid: u32) -> Option<Process> {
    let handle = Handle::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
    let mut image = [0u16; 1024];
    let mut length = image.len() as u32;
    let named =
        unsafe { QueryFullProcessImageNameW(handle.0, PROCESS_NAME_WIN32, image.as_mut_ptr(), &mut length) };
    if named == 0 {
        return None;
    }
    Some(Process {
        started: started(&handle)?,
        image: from_wide(&image[..length as usize]),
    })
}

/// Whether `pid` is still the process that started then.
pub fn is_still(pid: u32, then: u64) -> bool {
    Handle::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })
        .and_then(|handle| started(&handle))
        == Some(then)
}

fn started(process: &Handle) -> Option<u64> {
    unsafe {
        let (mut created, mut exited, mut kernel, mut user): (FILETIME, FILETIME, FILETIME, FILETIME) =
            mem::zeroed();
        let ok = GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user) != 0;
        ok.then_some(u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_is_known_and_a_reused_id_is_not() {
        let me = std::process::id();
        let found = process(me).unwrap();
        assert_eq!(
            found.image.to_lowercase(),
            std::env::current_exe().unwrap().to_string_lossy().to_lowercase()
        );
        assert!(is_still(me, found.started));
        assert!(!is_still(me, found.started + 1));
        assert_eq!(process(4), None);
    }
}
