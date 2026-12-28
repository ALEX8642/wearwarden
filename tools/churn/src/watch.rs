use crate::{handles, util::wide};
use ferrisetw::{
    parser::{Parser, Pointer},
    provider::Provider,
    schema_locator::SchemaLocator,
    trace::{TraceProperties, UserTrace},
    EventRecord,
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    mem,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use wearwarden_core::tracefilter::WriteFilter;
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME},
    Storage::FileSystem::QueryDosDeviceW,
    System::{Diagnostics::Etw::*, ProcessStatus::*, Threading::*},
};

const SESSION: &str = "wearwarden-churn";
const KERNEL_FILE: &str = "EDD08927-9CC4-4E65-B970-C2560FB5C289";
const KEYWORDS: u64 = 0x10 | 0x20 | 0x80 | 0x200 | 0x400 | 0x800;
const MOST_FILES: usize = 5000;
const MOST_NAMES: usize = 20_000;
const RATIO: u64 = 20;

struct File {
    program: String,
    written: u64,
    size: u64,
    /// Times it was deleted or replaced: rotation and temporary files, not rewriting in place.
    replaced: u32,
}

#[derive(Default)]
struct State {
    files: HashMap<String, File>,
    names: HashMap<usize, String>,
    by_key: HashMap<usize, String>,
    programs: HashMap<u32, String>,
    filter: WriteFilter,
    /// File object to (pid, bytes, end) until its name is found.
    unnamed: HashMap<usize, (u32, u64, u64)>,
    events: u64,
    evicted: u64,
    unfound: u64,
}

fn program(pid: u32) -> String {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return format!("pid {pid}");
        }
        let mut name = [0u16; 1024];
        let mut length = name.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, name.as_mut_ptr(), &mut length);
        CloseHandle(process);
        if ok == 0 {
            return format!("pid {pid}");
        }
        let full = String::from_utf16_lossy(&name[..length as usize]);
        full.rsplit('\\').next().unwrap_or(&full).to_string()
    }
}

impl State {
    fn add(&mut self, path: &str, pid: u32, bytes: u64, end: u64) {
        if let Some(f) = self.files.get_mut(path) {
            f.written += bytes;
            f.size = f.size.max(end);
            return;
        }
        if self.files.len() >= MOST_FILES {
            // Forget files written about once, which is most of an update or a download, and only
            // if that is not enough the least wasteful of the rest.
            let waste = |f: &File| f.written.saturating_sub(f.size);
            let before = self.files.len();
            self.files.retain(|_, f| waste(f) > f.size);
            if self.files.len() > MOST_FILES / 2 {
                let mut wasted: Vec<u64> = self.files.values().map(waste).collect();
                wasted.sort_unstable();
                let middle = wasted[wasted.len() / 2];
                self.files.retain(|_, f| waste(f) > middle);
            }
            self.evicted += (before - self.files.len()) as u64;
        }
        let program = self.programs.entry(pid).or_insert_with(|| program(pid)).clone();
        self.files.insert(
            path.to_string(),
            File {
                program,
                written: bytes,
                size: end,
                replaced: 0,
            },
        );
    }

    fn event(&mut self, record: &EventRecord, locator: &SchemaLocator) {
        let id = record.event_id();
        if !matches!(id, 10 | 12 | 16 | 26 | 27) {
            return;
        }
        let Ok(schema) = locator.event_schema(record) else {
            return;
        };
        let p = Parser::create(record, &schema);
        let pointer = |field: &str| p.try_parse::<Pointer>(field).ok().map(|v| *v);
        self.events += 1;
        match id {
            10 => {
                if let (Some(k), Ok(n)) = (pointer("FileKey"), p.try_parse::<String>("FileName")) {
                    if self.by_key.len() >= MOST_NAMES {
                        self.by_key.clear();
                    }
                    self.by_key.insert(k, n);
                }
            }
            12 => {
                if let (Some(o), Ok(n)) = (pointer("FileObject"), p.try_parse::<String>("FileName")) {
                    if self.names.len() >= MOST_NAMES {
                        self.names.clear();
                    }
                    self.names.insert(o, n);
                }
            }
            16 => {
                let (Some(object), Ok(size), Ok(offset), Ok(flags)) = (
                    pointer("FileObject"),
                    p.try_parse::<u32>("IOSize"),
                    p.try_parse::<u64>("ByteOffset"),
                    p.try_parse::<u32>("IOFlags"),
                ) else {
                    return;
                };
                if !self.filter.accept(object, offset, size, flags) {
                    return;
                }
                let (pid, end) = (record.process_id(), offset.saturating_add(size.into()));
                let name = self
                    .names
                    .get(&object)
                    .or_else(|| pointer("FileKey").and_then(|k| self.by_key.get(&k)))
                    .cloned();
                match name {
                    Some(n) => self.add(&n, pid, size.into(), end),
                    None if self.unnamed.len() < MOST_NAMES => {
                        let u = self.unnamed.entry(object).or_insert((pid, 0, 0));
                        u.1 += u64::from(size);
                        u.2 = u.2.max(end);
                    }
                    None => {}
                }
            }
            26 => {
                if let Ok(path) = p.try_parse::<String>("FilePath") {
                    if let Some(f) = self.files.get_mut(&path) {
                        f.replaced += 1;
                    }
                }
            }
            27 => {
                if let (Some(o), Ok(to)) = (pointer("FileObject"), p.try_parse::<String>("FilePath")) {
                    if let Some(old) = self.names.get(&o).and_then(|from| self.files.remove(from)) {
                        let f = self.files.entry(to).or_insert_with(|| File {
                            program: old.program.clone(),
                            written: 0,
                            size: 0,
                            replaced: 0,
                        });
                        f.replaced += old.replaced + 1;
                        f.written += old.written;
                        f.size = f.size.max(old.size);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Name the files that were open before we started looking. Each object is asked about once.
fn name_open_files(state: &Mutex<State>, asked: &mut HashSet<usize>) {
    let objects: HashSet<usize> = {
        let s = state.lock().unwrap();
        s.unnamed
            .keys()
            .filter(|o| !asked.contains(*o))
            .copied()
            .collect()
    };
    if objects.is_empty() {
        return;
    }
    let found = handles::names(&objects).unwrap_or_default();
    let mut s = state.lock().unwrap();
    for object in objects {
        asked.insert(object);
        if let Some(name) = found.get(&object) {
            if let Some((pid, bytes, end)) = s.unnamed.remove(&object) {
                s.add(name, pid, bytes, end);
            }
            s.names.insert(object, name.clone());
        }
    }
}

fn cpu_seconds() -> f64 {
    let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
    unsafe {
        let [mut a, mut b, mut kernel, mut user]: [FILETIME; 4] = mem::zeroed();
        GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut kernel, &mut user);
        (ticks(kernel) + ticks(user)) as f64 / 1e7
    }
}

fn memory_mb() -> (usize, usize) {
    unsafe {
        let mut m: PROCESS_MEMORY_COUNTERS = mem::zeroed();
        let size = mem::size_of_val(&m) as u32;
        GetProcessMemoryInfo(GetCurrentProcess(), &mut m, size);
        (m.WorkingSetSize >> 20, m.PeakWorkingSetSize >> 20)
    }
}

/// Query or stop our session; returns (events lost, buffers lost).
fn control(code: EVENT_TRACE_CONTROL) -> (u32, u32) {
    #[repr(C)]
    struct Props {
        p: EVENT_TRACE_PROPERTIES,
        names: [u16; 2048],
    }
    unsafe {
        let mut props: Box<Props> = Box::new(mem::zeroed());
        props.p.Wnode.BufferSize = mem::size_of::<Props>() as u32;
        props.p.LoggerNameOffset = mem::size_of::<EVENT_TRACE_PROPERTIES>() as u32;
        props.p.LogFileNameOffset = props.p.LoggerNameOffset + 2048;
        ControlTraceW(mem::zeroed(), wide(SESSION).as_ptr(), &mut props.p, code);
        (props.p.EventsLost, props.p.RealTimeBuffersLost)
    }
}

fn drives() -> Vec<(String, String)> {
    (b'A'..=b'Z')
        .filter_map(|letter| {
            let drive = format!("{}:", letter as char);
            let mut target = [0u16; 512];
            let n = unsafe { QueryDosDeviceW(wide(&drive).as_ptr(), target.as_mut_ptr(), 512) };
            (n > 0).then(|| (crate::util::from_wide(&target), drive))
        })
        .collect()
}

/// One block: what it cost, then waste per program with its worst files.
fn report(state: &Mutex<State>, started: Instant, log: &str) {
    let drives = drives();
    let (lost, buffers) = control(EVENT_TRACE_CONTROL_QUERY);
    let (memory, peak) = memory_mb();
    let s = state.lock().unwrap();
    let ran = started.elapsed().as_secs_f64();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut out = format!(
        "== {now} ran {ran:.0}s cpu {:.1}s ({:.3}% of one core) memory {memory}MB peak {peak}MB \
         events {} lost {lost} buffers-lost {buffers} files {} forgotten {} unnamed {}\n",
        cpu_seconds(),
        100.0 * cpu_seconds() / ran,
        s.events,
        s.files.len(),
        s.evicted,
        s.unnamed.len() as u64 + s.unfound,
    );
    let mut programs: HashMap<&str, (u64, u64, Vec<(u64, String)>)> = HashMap::new();
    for (path, f) in &s.files {
        let path = wearwarden_core::paths::dos_path(path, &drives);
        let size = f.size.max(fs::metadata(&path).map_or(0, |m| m.len())).max(1);
        let p = programs.entry(&f.program).or_default();
        p.0 += f.written;
        if f.written > size.saturating_mul(RATIO) {
            p.1 += f.written - size;
            p.2.push((
                f.written - size,
                format!("{path} size {size} written {} replaced {}", f.written, f.replaced),
            ));
        }
    }
    let mut programs: Vec<_> = programs.into_iter().collect();
    programs.sort_by_key(|(_, p)| std::cmp::Reverse((p.1, p.0)));
    for (name, (written, waste, mut files)) in programs.into_iter().take(12) {
        out += &format!(
            "  {name}: waste {}MB of {}MB written\n",
            waste >> 20,
            written >> 20
        );
        files.sort_by_key(|f| std::cmp::Reverse(f.0));
        for (_, file) in files.into_iter().take(3) {
            out += &format!("      {file}\n");
        }
    }
    drop(s);
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(log) {
        let _ = f.write_all(out.as_bytes());
    }
}

pub fn run() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [log, hours] = &args[..] else {
        eprintln!("usage: churn <log file> <hours>");
        return;
    };
    let length = Duration::from_secs_f64(hours.parse::<f64>().unwrap_or(24.0) * 3600.0);
    handles::enable_debug_privilege();
    control(EVENT_TRACE_CONTROL_STOP);
    let state = Arc::new(Mutex::new(State::default()));
    let shared = state.clone();
    let provider = Provider::by_guid(KERNEL_FILE)
        .any(KEYWORDS)
        .add_callback(move |r: &EventRecord, l: &SchemaLocator| shared.lock().unwrap().event(r, l))
        .build();
    let trace = UserTrace::new()
        .named(SESSION.to_string())
        .set_trace_properties(TraceProperties {
            buffer_size: 256,
            min_buffer: 32,
            max_buffer: 96,
            ..Default::default()
        })
        .enable(provider)
        .start_and_process()
        .expect("trace");
    let started = Instant::now();
    let mut asked = HashSet::new();
    let mut reported = Instant::now();
    let mut hourly = Instant::now();
    while started.elapsed() < length {
        thread::sleep(Duration::from_secs(15));
        name_open_files(&state, &mut asked);
        if reported.elapsed() >= Duration::from_secs(600) || started.elapsed() < Duration::from_secs(90) {
            reported = Instant::now();
            report(&state, started, log);
        }
        if hourly.elapsed() >= Duration::from_secs(3600) {
            // Addresses and process ids are reused.
            hourly = Instant::now();
            asked.clear();
            let mut s = state.lock().unwrap();
            s.programs.clear();
            s.filter = WriteFilter::default();
            s.unfound += s.unnamed.len() as u64;
            s.unnamed.clear();
        }
    }
    report(&state, started, log);
    let _ = trace.stop();
}
