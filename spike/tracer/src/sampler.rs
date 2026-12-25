//! Throwaway: what does reading every process's write counter once a minute cost?
use std::{env, mem, thread, time::Duration};
use windows_sys::Win32::{Foundation::*, System::{Diagnostics::ToolHelp::*, Threading::*}};

fn main() {
    let minutes: u64 = env::args().nth(1).and_then(|s| s.parse().ok()).expect("usage: sampler <minutes>");
    let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7;
    for _ in 0..minutes {
        let (mut seen, mut read) = (0u32, 0u32);
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            let mut e: PROCESSENTRY32W = mem::zeroed();
            e.dwSize = mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut ok = Process32FirstW(snap, &mut e);
            while ok != 0 {
                seen += 1;
                let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, e.th32ProcessID);
                if !h.is_null() {
                    let mut io: IO_COUNTERS = mem::zeroed();
                    if GetProcessIoCounters(h, &mut io) != 0 { read += 1; }
                    CloseHandle(h);
                }
                ok = Process32NextW(snap, &mut e);
            }
            CloseHandle(snap);
        }
        println!("processes={seen} readable={read}");
        thread::sleep(Duration::from_secs(60));
    }
    unsafe {
        let (mut c, mut x, mut k, mut u) = mem::zeroed();
        GetProcessTimes(GetCurrentProcess(), &mut c, &mut x, &mut k, &mut u);
        let used = t(k) + t(u);
        println!("cpu_seconds={used:.3} percent_of_one_core={:.3}", used / (minutes * 60) as f64 * 100.0);
    }
}
