//! Throwaway: trace Microsoft-Windows-Kernel-File, total writes per (pid, file).
use ferrisetw::{parser::{Parser, Pointer}, provider::Provider, schema_locator::SchemaLocator,
    trace::{TraceTrait, UserTrace}, EventRecord};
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
                    let name = ptr(&p, "FileObject").and_then(|o| s.by_object.get(&o).cloned())
                        .or_else(|| ptr(&p, "FileKey").and_then(|k| s.by_key.get(&k).cloned()));
                    if name.is_none() { s.unresolved += size as u64; }
                    let e = s.writes.entry((pid, name.unwrap_or_else(|| "<unknown>".into()))).or_default();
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
    let trace = UserTrace::new().named(SESSION.to_string()).enable(provider)
        .start_and_process().expect("start trace (needs admin)");
    let before = cpu_seconds();
    thread::sleep(Duration::from_secs(secs));
    println!("{}", lost_events());
    let used = cpu_seconds() - before;
    trace.stop().expect("stop trace");
    let s = state.lock().unwrap();
    println!("cpu_seconds={used:.2} percent_of_one_core={:.2}", used / secs as f64 * 100.0);
    println!("events={} unresolved_bytes={} parse_errors={}", s.events, s.unresolved, s.parse_errors);
    let mut top: Vec<_> = s.writes.iter().collect();
    top.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
    for ((pid, name), (bytes, end)) in top.into_iter().take(20) {
        println!("write pid={pid} bytes={bytes} size={end} {name}");
    }
    for ((pid, name), n) in s.renames.iter().filter(|(_, n)| **n >= 10) {
        println!("rename pid={pid} count={n} to {name}");
    }
}
