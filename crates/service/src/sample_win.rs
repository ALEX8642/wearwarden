use crate::util::{from_wide, Handle};
use std::{
    mem,
    path::{Path, PathBuf},
};
use wearwarden_core::sample::{AppKey, ProcSample};
use windows_sys::Win32::{
    Foundation::FILETIME,
    System::{Diagnostics::ToolHelp::*, Threading::*},
};

/// Every process we may look at, with what it has written so far. The write total counts all
/// I/O the process did, not only to disk.
pub fn sample(publisher: &mut dyn FnMut(&Path) -> Option<String>) -> Vec<(ProcSample, PathBuf)> {
    pids().into_iter().filter_map(|pid| one(pid, publisher)).collect()
}

fn pids() -> Vec<u32> {
    let mut pids = Vec::new();
    unsafe {
        let Some(snapshot) = Handle::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)) else {
            return pids;
        };
        let mut entry: PROCESSENTRY32W = mem::zeroed();
        entry.dwSize = mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot.0, &mut entry);
        while more != 0 {
            pids.push(entry.th32ProcessID);
            more = Process32NextW(snapshot.0, &mut entry);
        }
    }
    pids
}

fn one(pid: u32, publisher: &mut dyn FnMut(&Path) -> Option<String>) -> Option<(ProcSample, PathBuf)> {
    unsafe {
        let process = Handle::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid))?;
        let (mut created, mut exited, mut kernel, mut user): (FILETIME, FILETIME, FILETIME, FILETIME) =
            mem::zeroed();
        let mut io: IO_COUNTERS = mem::zeroed();
        let mut image = [0u16; 1024];
        let mut length = image.len() as u32;
        if GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user) == 0
            || GetProcessIoCounters(process.0, &mut io) == 0
            || QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, image.as_mut_ptr(), &mut length) == 0
        {
            return None;
        }
        let path = PathBuf::from(from_wide(&image[..length as usize]));
        let program = path.file_name()?.to_string_lossy().to_lowercase();
        let sample = ProcSample {
            pid,
            started: u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime),
            app: AppKey {
                publisher: publisher(&path),
                program,
            },
            written: io.WriteTransferCount,
        };
        Some((sample, path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_is_listed_with_its_writes() {
        std::fs::write(std::env::temp_dir().join("ww-sample.bin"), vec![0u8; 1_000_000]).unwrap();
        let me = std::process::id();
        let all = sample(&mut |_| None);
        let (mine, path) = all.iter().find(|(s, _)| s.pid == me).unwrap();
        assert!(mine.written >= 1_000_000 && mine.started > 0);
        assert_eq!(
            mine.app.program,
            path.file_name().unwrap().to_string_lossy().to_lowercase()
        );
    }
}
