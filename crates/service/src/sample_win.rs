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

/// Those of `wanted` (id, when it started) that are still the same process. While the handles are
/// held, Windows cannot give their ids to another.
pub fn hold(wanted: &[(u32, u64)]) -> (Vec<Handle>, Vec<u32>) {
    wanted
        .iter()
        .filter_map(|&(pid, then)| {
            let process = Handle::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) })?;
            (started(&process)? == then).then_some((process, pid))
        })
        .unzip()
}

fn started(process: &Handle) -> Option<u64> {
    unsafe {
        let (mut created, mut exited, mut kernel, mut user): (FILETIME, FILETIME, FILETIME, FILETIME) =
            mem::zeroed();
        let ok = GetProcessTimes(process.0, &mut created, &mut exited, &mut kernel, &mut user) != 0;
        ok.then_some(u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
    }
}

fn one(pid: u32, publisher: &mut dyn FnMut(&Path) -> Option<String>) -> Option<(ProcSample, PathBuf)> {
    unsafe {
        let process = Handle::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid))?;
        let started = started(&process)?;
        let mut io: IO_COUNTERS = mem::zeroed();
        let mut image = [0u16; 1024];
        let mut length = image.len() as u32;
        if GetProcessIoCounters(process.0, &mut io) == 0
            || QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, image.as_mut_ptr(), &mut length) == 0
        {
            return None;
        }
        let path = PathBuf::from(from_wide(&image[..length as usize]));
        let program = path.file_name()?.to_string_lossy().to_lowercase();
        let sample = ProcSample {
            pid,
            started,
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
    fn a_reused_process_id_is_not_held() {
        let me = std::process::id();
        let all = sample(&mut |_| None);
        let then = all.iter().find(|(s, _)| s.pid == me).unwrap().0.started;
        assert_eq!(hold(&[(me, then), (me, then + 1)]).1, [me]);
    }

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
