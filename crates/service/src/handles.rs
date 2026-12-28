//! Names for files that were already open when a trace started: find the process's handle whose
//! kernel object is the one the trace mentions.
use crate::util::{from_wide, wide, Handle};
use std::{
    collections::{HashMap, HashSet},
    mem, ptr,
};
use windows_sys::Win32::{
    Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS, LUID},
    Security::*,
    Storage::FileSystem::{GetFileType, GetFinalPathNameByHandleW, FILE_TYPE_DISK},
    System::Threading::*,
};

const SYSTEM_EXTENDED_HANDLE_INFORMATION: u32 = 64;
const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;

#[link(name = "ntdll")]
extern "system" {
    fn NtQuerySystemInformation(class: u32, out: *mut u8, length: u32, needed: *mut u32) -> i32;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Entry {
    object: usize,
    pid: usize,
    handle: usize,
    access: u32,
    backtrace: u16,
    kind: u16,
    attributes: u32,
    reserved: u32,
}

/// Needed for the handle list to include kernel object addresses.
pub fn enable_debug_privilege() {
    unsafe {
        let mut token = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token) == 0 {
            return;
        }
        let Some(token) = Handle::new(token) else { return };
        let mut id: LUID = mem::zeroed();
        if LookupPrivilegeValueW(ptr::null(), wide("SeDebugPrivilege").as_ptr(), &mut id) == 0 {
            return;
        }
        let privileges = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            Privileges: [LUID_AND_ATTRIBUTES {
                Luid: id,
                Attributes: SE_PRIVILEGE_ENABLED,
            }],
        };
        AdjustTokenPrivileges(token.0, 0, &privileges, 0, ptr::null_mut(), ptr::null_mut());
    }
}

/// `None` if Windows will not say.
fn all_handles() -> Option<Vec<Entry>> {
    let mut size = 1 << 22;
    loop {
        let mut buffer = vec![0u64; size / 8];
        let status = unsafe {
            NtQuerySystemInformation(
                SYSTEM_EXTENDED_HANDLE_INFORMATION,
                buffer.as_mut_ptr().cast(),
                size as u32,
                ptr::null_mut(),
            )
        };
        if status == STATUS_INFO_LENGTH_MISMATCH && size < 1 << 28 {
            size *= 2;
            continue;
        }
        if status < 0 {
            return None;
        }
        // Layout: count, reserved, then the entries.
        let count = buffer[0] as usize;
        let fits = (size - 16) / mem::size_of::<Entry>();
        let first = unsafe { buffer.as_ptr().add(2).cast::<Entry>() };
        return Some(unsafe { std::slice::from_raw_parts(first, count.min(fits)) }.to_vec());
    }
}

/// Paths of the disk files among `objects` that some process holds open, or `None` if Windows gave
/// no list of what is open.
pub fn names(objects: &HashSet<usize>) -> Option<HashMap<usize, String>> {
    let mut found = HashMap::new();
    for entry in all_handles()? {
        let pid = entry.pid as u32;
        if !objects.contains(&entry.object) || found.contains_key(&entry.object) {
            continue;
        }
        if let Some(path) = path_of(pid, entry.handle) {
            found.insert(entry.object, path);
        }
    }
    Some(found)
}

fn path_of(pid: u32, handle: usize) -> Option<String> {
    unsafe {
        let process = Handle::new(OpenProcess(PROCESS_DUP_HANDLE, 0, pid))?;
        let mut copy = ptr::null_mut();
        let ok = DuplicateHandle(
            process.0,
            handle as _,
            GetCurrentProcess(),
            &mut copy,
            0,
            0,
            DUPLICATE_SAME_ACCESS,
        );
        if ok == 0 {
            return None;
        }
        let copy = Handle::new(copy)?;
        // Asking a pipe for its name can hang; only disk files are asked.
        if GetFileType(copy.0) != FILE_TYPE_DISK {
            return None;
        }
        let mut name = [0u16; 1024];
        let length = GetFinalPathNameByHandleW(copy.0, name.as_mut_ptr(), name.len() as u32, 0);
        if length == 0 || length as usize >= name.len() {
            return None;
        }
        Some(from_wide(&name).trim_start_matches(r"\\?\").to_string())
    }
}
