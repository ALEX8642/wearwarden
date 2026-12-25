//! Throwaway: trace Microsoft-Windows-Kernel-File, total writes per (pid, file).
use ferrisetw::{parser::{Parser, Pointer}, provider::{kernel_providers, Provider}, schema_locator::SchemaLocator,
    trace::{KernelTrace, TraceProperties, UserTrace}, EventRecord};
use std::{collections::HashMap, env, mem, sync::{Arc, Mutex}, thread, time::Duration};
use windows_sys::Win32::System::{Diagnostics::Etw::*, Threading::*};

const SESSION: &str = "writewatch-spike";
const KERNEL_FILE: &str = "EDD08927-9CC4-4E65-B970-C2560FB5C289";
// FILENAME | FILEIO | CREATE | WRITE | RENAME_SETLINK_PATH
const KEYWORDS: u64 = 0x10 | 0x20 | 0x80 | 0x200 | 0x800;

#[derive(Default)]
struct State {
    by_object: HashMap<usize, String>,
    by_key: HashMap<usize, String>,
    writes: HashMap<(u32, String), (u64, u64)>, // bytes, largest end offset
    renames: HashMap<(u32, String), u64>,
    pending: HashMap<(u32, usize), (u64, u64)>, // writes whose file had no name yet
    rundown: HashMap<usize, String>,
    paging_bytes: HashMap<u32, u64>,
    last: HashMap<usize, (u64, u32, u32)>, // per file object: offset, size, flags of the last write
    repeats: HashMap<(u32, u32), u64>,     // (flags before, flags now) -> bytes dropped as duplicates
    kernel_opcodes: HashMap<u8, u64>,
    events: u64,
    unresolved: u64,
    parse_errors: u64,
}

fn ptr(p: &Parser, name: &str) -> Option<usize> {
    p.try_parse::<Pointer>(name).ok().map(|v| *v)
}

fn cpu_seconds() -> f64 {
    unsafe {
        let (mut c, mut e, mut k, mut u) = mem::zeroed();
        GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u);
        let t = |f: windows_sys::Win32::Foundation::FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 1e7;
        t(k) + t(u)
    }
}

fn lost_events() -> String {
    #[repr(C)]
    struct Props { p: EVENT_TRACE_PROPERTIES, names: [u16; 2048] }
    unsafe {
        let mut props: Box<Props> = Box::new(mem::zeroed());
        props.p.Wnode.BufferSize = mem::size_of::<Props>() as u32;
        props.p.LoggerNameOffset = mem::size_of::<EVENT_TRACE_PROPERTIES>() as u32;
        props.p.LogFileNameOffset = props.p.LoggerNameOffset + 2048;
        let name: Vec<u16> = SESSION.encode_utf16().chain([0]).collect();
        let rc = ControlTraceW(mem::zeroed(), name.as_ptr(), &mut props.p, EVENT_TRACE_CONTROL_QUERY);
        format!("query rc={rc} events_lost={} realtime_buffers_lost={}", props.p.EventsLost, props.p.RealTimeBuffersLost)
    }
}

fn stop_session(name: &str) -> u32 {
    #[repr(C)]
    struct Props { p: EVENT_TRACE_PROPERTIES, names: [u16; 2048] }
    unsafe {
        let mut props: Box<Props> = Box::new(mem::zeroed());
        props.p.Wnode.BufferSize = mem::size_of::<Props>() as u32;
        props.p.LoggerNameOffset = mem::size_of::<EVENT_TRACE_PROPERTIES>() as u32;
        props.p.LogFileNameOffset = props.p.LoggerNameOffset + 2048;
        let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
        ControlTraceW(mem::zeroed(), wide.as_ptr(), &mut props.p, EVENT_TRACE_CONTROL_STOP)
    }
}

fn main() {
    let secs: u64 = env::args().nth(1).and_then(|s| s.parse().ok()).expect("usage: tracer <seconds>");
    let state = Arc::new(Mutex::new(State::default()));
    let shared = state.clone();
    let provider = Provider::by_guid(KERNEL_FILE)
        .any(KEYWORDS)
        .add_callback(move |r: &EventRecord, l: &SchemaLocator| {
            let id = r.event_id();
            if !matches!(id, 10 | 12 | 16 | 27) { return; }
            let mut s = shared.lock().unwrap();
            s.events += 1;
            let Ok(schema) = l.event_schema(r) else { s.parse_errors += 1; return };
            let p = Parser::create(r, &schema);
            let pid = r.process_id();
            match id {
                10 => if let (Some(k), Ok(n)) = (ptr(&p, "FileKey"), p.try_parse::<String>("FileName")) { s.by_key.insert(k, n); },
                12 => if let (Some(o), Ok(n)) = (ptr(&p, "FileObject"), p.try_parse::<String>("FileName")) { s.by_object.insert(o, n); },
                16 => {
                    let (Ok(size), Ok(off)) = (p.try_parse::<u32>("IOSize"), p.try_parse::<u64>("ByteOffset")) else { s.parse_errors += 1; return };
                    // IRP_PAGING_IO | IRP_SYNCHRONOUS_PAGING_IO: the cache flushing data already counted
                    let Ok(flags) = p.try_parse::<u32>("IOFlags") else { s.parse_errors += 1; return };
                    if flags & 0x42 != 0 { *s.paging_bytes.entry(pid).or_default() += size as u64; return; }
                    if let Some(o) = ptr(&p, "FileObject") {
                        if let Some((o2, s2, f2)) = s.last.insert(o, (off, size, flags)) {
                            // A fast-path attempt (no IRP flags) reissued as an IRP is one write logged twice.
                            if (o2, s2) == (off, size) && f2 == 0 && flags != 0 {
                                *s.repeats.entry((f2, flags)).or_default() += size as u64;
                                return;
                            }
                        }
                    }
                    let name = ptr(&p, "FileObject").and_then(|o| s.by_object.get(&o).cloned())
                        .or_else(|| ptr(&p, "FileKey").and_then(|k| s.by_key.get(&k).cloned()));
                    let e = match name {
                        Some(n) => s.writes.entry((pid, n)).or_default(),
                        None => s.pending.entry((pid, ptr(&p, "FileKey").unwrap_or(0))).or_default(),
                    };
                    e.0 += size as u64;
                    e.1 = e.1.max(off.saturating_add(size as u64));
                }
                _ => match p.try_parse::<String>("FilePath") {
                    Ok(to) => *s.renames.entry((pid, to)).or_default() += 1,
                    Err(_) => s.parse_errors += 1,
                },
            }
        })
        .build();
    // The kernel logger lists the names of already-open files when it stops.
    let names = state.clone();
    let rundown = Provider::kernel(&kernel_providers::DISK_FILE_IO_PROVIDER)
        .add_callback(move |r: &EventRecord, l: &SchemaLocator| {
            *names.lock().unwrap().kernel_opcodes.entry(r.opcode()).or_default() += 1;
            if !matches!(r.opcode(), 0 | 32 | 36) { return; }
            let Ok(schema) = l.event_schema(r) else { return };
            let p = Parser::create(r, &schema);
            if let (Some(o), Ok(n)) = (ptr(&p, "FileObject"), p.try_parse::<String>("FileName")) {
                names.lock().unwrap().rundown.insert(o, n);
            }
        })
        .build();
    let kernel = KernelTrace::new().named(format!("{SESSION}-names")).enable(rundown)
        .start_and_process().expect("start kernel trace");
    let trace = UserTrace::new().named(SESSION.to_string())
        .set_trace_properties(TraceProperties { buffer_size: 512, min_buffer: 64, max_buffer: 256, ..Default::default() })
        .enable(provider)
        .start_and_process().expect("start trace (needs admin)");
    let before = cpu_seconds();
    thread::sleep(Duration::from_secs(secs));
    println!("{}", lost_events());
    let used = cpu_seconds() - before;
    trace.stop().expect("stop trace");
    // Stop the session first and keep consuming, so the closing name list is delivered.
    println!("stop kernel rc={}", stop_session(&format!("{SESSION}-names")));
    thread::sleep(Duration::from_secs(5));
    let _ = kernel.stop();
    let mut guard = state.lock().unwrap();
    let s = &mut *guard;
    for ((pid, key), (bytes, end)) in s.pending.drain() {
        let name = s.rundown.get(&key).or_else(|| s.by_key.get(&key)).cloned()
            .unwrap_or_else(|| { s.unresolved += bytes; "<unknown>".into() });
        let e = s.writes.entry((pid, name)).or_default();
        e.0 += bytes;
        e.1 = e.1.max(end);
    }
    for ((a, b), n) in &s.repeats { println!("repeat flags {a:#x} -> {b:#x} bytes={n}"); }
    println!("kernel_opcodes={:?}", s.kernel_opcodes);
    println!("rundown_names={} paging_bytes_total={}", s.rundown.len(), s.paging_bytes.values().sum::<u64>());
    println!("cpu_seconds={used:.2} percent_of_one_core={:.2}", used / secs as f64 * 100.0);
    println!("events={} unresolved_bytes={} parse_errors={}", s.events, s.unresolved, s.parse_errors);
    for (pid, b) in s.paging_bytes.iter().filter(|(_, b)| **b > 100_000_000) {
        println!("paging pid={pid} bytes={b}");
    }
    let mut top: Vec<_> = s.writes.iter().collect();
    top.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
    for ((pid, name), (bytes, end)) in top.into_iter().take(20) {
        println!("write pid={pid} bytes={bytes} size={end} {name}");
    }
    for ((pid, name), n) in s.renames.iter().filter(|(_, n)| **n >= 10) {
        println!("rename pid={pid} count={n} to {name}");
    }
}
