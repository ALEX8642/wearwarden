//! Watch every file write for as long as the service runs.
use crate::{
    handles,
    sample_win::{is_still, process},
    util::{from_wide, wide},
};
use ferrisetw::{
    parser::{Parser, Pointer},
    provider::Provider,
    schema_locator::SchemaLocator,
    trace::{TraceProperties, UserTrace},
    EventRecord,
};
use std::{
    collections::{HashMap, HashSet},
    fs, mem,
    sync::{
        mpsc::{Receiver, RecvTimeoutError},
        Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant, SystemTime},
};
use wearwarden_core::{
    diag::Code,
    lookup::Lookup,
    meter::{Drained, Meter, Program},
    paths::dos_path,
    recorder,
    tracefilter::WriteFilter,
};
use windows_sys::Win32::{Storage::FileSystem::QueryDosDeviceW, System::Diagnostics::Etw::*};

/// The installer stops this session by name.
const SESSION: &str = "wearwarden-inspect";
const KERNEL_FILE: &str = "EDD08927-9CC4-4E65-B970-C2560FB5C289";
// FILENAME | FILEIO | CREATE | WRITE | RENAME_SETLINK_PATH
const KEYWORDS: u64 = 0x10 | 0x20 | 0x80 | 0x200 | 0x800;
const LOOK_EVERY: Duration = Duration::from_secs(15);
/// The least time between restarts of a trace that keeps losing events.
const RESTART_AFTER: Duration = Duration::from_secs(300);
const RETRY_AFTER: Duration = Duration::from_secs(300);
/// Longest wait for Windows to say that the PC woke up.
const LONGEST_PAUSE: Duration = Duration::from_secs(600);
/// Bounds memory if vast numbers of files are open.
const MOST_NAMES: usize = 20_000;

pub enum Power {
    Suspend,
    Resume,
}

/// Writes to a file that is not named yet.
struct Unnamed {
    program: Program,
    bytes: u64,
    end: u64,
    /// Its name was looked for and not found.
    asked: bool,
}

#[derive(Default)]
struct State {
    /// Open files by kernel object. `None` for what is not on a drive with a letter.
    names: HashMap<usize, Option<String>>,
    by_key: HashMap<usize, Option<String>>,
    unnamed: HashMap<usize, Unnamed>,
    /// Who a process id is, and when that process started. `None` if it cannot be told.
    programs: HashMap<u32, Option<(u64, Program)>>,
    drives: Vec<(String, String)>,
    filter: WriteFilter,
    meter: Meter,
    hour: u32,
    lost: bool,
}

/// The counts, shared by the trace and the engine.
#[derive(Clone, Default)]
pub struct Watch(Arc<Mutex<State>>);

fn pointer(p: &Parser, field: &str) -> Option<usize> {
    p.try_parse::<Pointer>(field).ok().map(|v| *v)
}

/// Hours since 1970.
pub fn hour() -> u32 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| (d.as_secs() / 3600) as u32)
}

impl State {
    /// The path as people see it, if it is on a drive with a letter.
    fn on_a_drive(&self, path: &str) -> Option<String> {
        let path = dos_path(path, &self.drives);
        (path.as_bytes().get(1..3) == Some(b":\\")).then_some(path)
    }

    fn program(&mut self, pid: u32) -> Option<Program> {
        self.programs
            .entry(pid)
            .or_insert_with(|| process(pid).map(|p| (p.started, p.image.into())))
            .as_ref()
            .map(|(_, program)| program.clone())
    }

    fn event(&mut self, record: &EventRecord, locator: &SchemaLocator) {
        let id = record.event_id();
        if !matches!(id, 10 | 12 | 16 | 27) {
            return;
        }
        let Ok(schema) = locator.event_schema(record) else {
            return;
        };
        let p = Parser::create(record, &schema);
        match id {
            10 => {
                if let (Some(k), Ok(n)) = (pointer(&p, "FileKey"), p.try_parse::<String>("FileName")) {
                    if self.by_key.len() >= MOST_NAMES {
                        self.by_key.clear();
                    }
                    let name = self.on_a_drive(&n);
                    self.by_key.insert(k, name);
                }
            }
            12 => {
                if let (Some(o), Ok(n)) = (pointer(&p, "FileObject"), p.try_parse::<String>("FileName")) {
                    if self.names.len() >= MOST_NAMES {
                        // Files still open are looked up again when next written.
                        self.names.clear();
                    }
                    // A new open reuses object addresses, so always replace.
                    let name = self.on_a_drive(&n);
                    self.names.insert(o, name);
                    self.unnamed.remove(&o);
                }
            }
            16 => self.write(record.process_id(), &p),
            27 => {
                if let (Some(o), Ok(to)) = (pointer(&p, "FileObject"), p.try_parse::<String>("FilePath")) {
                    let to = self.on_a_drive(&to);
                    if let (Some(Some(from)), Some(to)) = (self.names.get(&o), &to) {
                        self.meter.rename(from, to);
                    }
                    self.names.insert(o, to);
                }
            }
            _ => {}
        }
    }

    fn write(&mut self, pid: u32, p: &Parser) {
        let (Some(object), Ok(size), Ok(offset), Ok(flags)) = (
            pointer(p, "FileObject"),
            p.try_parse::<u32>("IOSize"),
            p.try_parse::<u64>("ByteOffset"),
            p.try_parse::<u32>("IOFlags"),
        ) else {
            return;
        };
        if !self.filter.accept(object, offset, size, flags) {
            return;
        }
        let Some(program) = self.program(pid) else {
            return;
        };
        let (bytes, end) = (u64::from(size), offset.saturating_add(size.into()));
        let name = self
            .names
            .get(&object)
            .or_else(|| pointer(p, "FileKey").and_then(|k| self.by_key.get(&k)));
        match name {
            Some(Some(path)) => self.meter.write(&program, path, bytes, end, self.hour),
            Some(None) => {}
            None => {
                if self.unnamed.len() >= MOST_NAMES && !self.unnamed.contains_key(&object) {
                    self.unnamed.clear();
                }
                let u = self.unnamed.entry(object).or_insert(Unnamed {
                    program,
                    bytes: 0,
                    end: 0,
                    asked: false,
                });
                u.bytes = u.bytes.saturating_add(bytes);
                u.end = u.end.max(end);
            }
        }
    }

    /// Names found for `asked`, and the lengths of files that look rewritten.
    fn learn(&mut self, found: Found) {
        for object in found.asked {
            let Some(name) = found.names.get(&object) else {
                if let Some(u) = self.unnamed.get_mut(&object) {
                    u.asked = true;
                }
                continue;
            };
            let name = self.on_a_drive(name);
            if let Some(u) = self.unnamed.remove(&object) {
                if let Some(path) = &name {
                    self.meter.write(&u.program, path, u.bytes, u.end, self.hour);
                }
                // Otherwise the object is another file by now.
                self.names.entry(object).or_insert(name);
            }
        }
        for (path, length) in found.lengths {
            self.meter.sized(&path, length);
        }
    }

    /// What was known about open files is no longer certain.
    fn forget_files(&mut self) {
        self.names.clear();
        self.by_key.clear();
        self.unnamed.clear();
        self.filter = WriteFilter::default();
    }
}

struct Found {
    asked: HashSet<usize>,
    names: HashMap<usize, String>,
    lengths: Vec<(String, u64)>,
}

impl Watch {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// What programs wrote since the last call, and whether some of it was missed.
    pub fn drain(&self) -> (Vec<Drained>, bool) {
        let mut s = self.state();
        s.hour = hour();
        let hour = s.hour;
        (s.meter.drain(hour), mem::take(&mut s.lost))
    }

    /// Keep watching. Returns only if `power` closes, when the service is ending.
    pub fn run(&self, power: &Receiver<Power>) {
        loop {
            match self.session(power) {
                Ok(true) => {}
                Ok(false) => return,
                Err(()) => {
                    recorder::fault(Code::Trace, None);
                    recorder::set_working("trace", false);
                    if let Err(RecvTimeoutError::Disconnected) = power.recv_timeout(RETRY_AFTER) {
                        return;
                    }
                }
            }
        }
    }

    /// One trace, until it should be started again. `false` when the service is ending.
    fn session(&self, power: &Receiver<Power>) -> Result<bool, ()> {
        handles::enable_debug_privilege();
        stop_stale();
        {
            let mut s = self.state();
            s.forget_files();
            s.drives = drives();
            s.hour = hour();
        }
        let shared = self.clone();
        let provider = Provider::by_guid(KERNEL_FILE)
            .any(KEYWORDS)
            .add_callback(move |r: &EventRecord, l: &SchemaLocator| shared.state().event(r, l))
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
            .map_err(|_| ())?;
        recorder::set_working("trace", true);
        let started = Instant::now();
        let mut lookup = Lookup::default();
        let mut waiting = 0;
        let mut lost_before = 0;
        loop {
            let ending = match power.recv_timeout(LOOK_EVERY) {
                Ok(Power::Suspend) => {
                    // Windows would go on queuing events, on disk once memory is full.
                    let _ = trace.stop();
                    recorder::debug("trace paused", 1);
                    return Ok(!wait_for_resume(power));
                }
                Ok(Power::Resume) | Err(RecvTimeoutError::Timeout) => false,
                Err(RecvTimeoutError::Disconnected) => true,
            };
            if ending {
                let _ = trace.stop();
                return Ok(false);
            }
            // Only a session that was stopped from outside cannot be asked.
            let lost = events_lost().ok_or(())?;
            if lost > lost_before {
                recorder::debug("events lost", lost - lost_before);
                lost_before = lost;
                self.state().lost = true;
                if started.elapsed() >= RESTART_AFTER {
                    let _ = trace.stop();
                    return Ok(true);
                }
                // An open file may have been missed, and its object now be another file.
                self.state().forget_files();
            }
            self.look(&mut lookup);
            waiting = if lookup.busy() { waiting + 1 } else { 0 };
            if waiting == 20 {
                recorder::fault(Code::Trace, None);
            }
        }
    }

    /// The slow part, done apart and without the lock, as events queue up while it is held.
    fn look(&self, lookup: &mut Lookup<Found>) {
        let processes: Vec<(u32, u64)> = {
            let mut s = self.state();
            s.drives = drives();
            s.hour = hour();
            s.programs.retain(|_, p| p.is_some());
            s.programs
                .iter()
                .filter_map(|(pid, p)| Some((*pid, p.as_ref()?.0)))
                .collect()
        };
        let ended: Vec<u32> = processes
            .into_iter()
            .filter(|(pid, started)| !is_still(*pid, *started))
            .map(|(pid, _)| pid)
            .collect();
        let (asked, unsized_files) = {
            let mut s = self.state();
            for pid in ended {
                s.programs.remove(&pid);
            }
            let asked: HashSet<usize> = s
                .unnamed
                .iter()
                .filter(|(_, u)| !u.asked)
                .map(|(object, _)| *object)
                .collect();
            (asked, s.meter.unsized_files())
        };
        if !asked.is_empty() || !unsized_files.is_empty() {
            lookup.start(move || Found {
                names: handles::names(&asked),
                asked,
                lengths: unsized_files
                    .into_iter()
                    .map(|path| {
                        let length = fs::symlink_metadata(&path).map_or(0, |m| m.len());
                        (path, length)
                    })
                    .collect(),
            });
        }
        if let Some(found) = lookup.take(Duration::from_secs(1)) {
            self.state().learn(found);
        }
    }
}

/// Whether the service is ending instead.
fn wait_for_resume(power: &Receiver<Power>) -> bool {
    let since = Instant::now();
    while let Some(left) = LONGEST_PAUSE.checked_sub(since.elapsed()) {
        match power.recv_timeout(left) {
            Ok(Power::Resume) | Err(RecvTimeoutError::Timeout) => break,
            Ok(Power::Suspend) => {}
            Err(RecvTimeoutError::Disconnected) => return true,
        }
    }
    false
}

/// Ask Windows about our session, or stop it. `None` if there is none.
fn control(code: EVENT_TRACE_CONTROL) -> Option<EVENT_TRACE_PROPERTIES> {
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
        let result = ControlTraceW(mem::zeroed(), wide(SESSION).as_ptr(), &mut props.p, code);
        (result == 0).then_some(props.p)
    }
}

/// Stop a session left behind by a crash or a kill. It would otherwise run until reboot.
pub fn stop_stale() {
    control(EVENT_TRACE_CONTROL_STOP);
}

fn events_lost() -> Option<u64> {
    control(EVENT_TRACE_CONTROL_QUERY).map(|p| u64::from(p.EventsLost) + u64::from(p.RealTimeBuffersLost))
}

fn drives() -> Vec<(String, String)> {
    (b'A'..=b'Z')
        .filter_map(|letter| {
            let drive = format!("{}:", letter as char);
            let mut target = [0u16; 512];
            let n = unsafe { QueryDosDeviceW(wide(&drive).as_ptr(), target.as_mut_ptr(), 512) };
            (n > 0).then(|| (from_wide(&target), drive))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Seek, Write},
        sync::mpsc,
        thread,
    };

    /// Needs admin rights.
    #[test]
    fn finds_temp_file_rewrites_and_names_files_opened_earlier() {
        let dir = std::env::temp_dir().join("ww-trace-test");
        fs::create_dir_all(&dir).unwrap();
        let chunk = vec![7u8; 5_000_000];
        let mut held = fs::File::create(dir.join("held.log")).unwrap();
        held.write_all(&chunk).unwrap();
        let watch = Watch::default();
        let (power, events) = mpsc::channel();
        let running = watch.clone();
        let tracer = thread::spawn(move || running.run(&events));
        thread::sleep(Duration::from_secs(3));
        for _ in 0..30 {
            fs::write(dir.join("index.tmp"), &chunk).unwrap();
            fs::rename(dir.join("index.tmp"), dir.join("index.json")).unwrap();
            held.rewind().unwrap();
            held.write_all(&chunk).unwrap();
            held.flush().unwrap();
            thread::sleep(Duration::from_millis(300));
        }
        // Long enough to find the names, and then the lengths.
        thread::sleep(LOOK_EVERY * 3);
        let (drained, lost) = watch.drain();
        // Pausing for sleep ends the trace, and waking starts another.
        power.send(Power::Suspend).unwrap();
        thread::sleep(Duration::from_secs(3));
        assert!(events_lost().is_none());
        power.send(Power::Resume).unwrap();
        thread::sleep(Duration::from_secs(3));
        assert!(events_lost().is_some());
        drop(power);
        tracer.join().unwrap();
        assert!(events_lost().is_none());
        drop(held);
        fs::remove_dir_all(&dir).unwrap();

        assert!(!lost);
        let me = std::env::current_exe().unwrap().to_string_lossy().to_lowercase();
        let mine = drained
            .iter()
            .find(|d| d.program.to_lowercase() == me)
            .unwrap_or_else(|| panic!("{drained:#?}"));
        assert!(mine.written >= 290_000_000, "{}", mine.written);
        for file in ["index.json", "held.log"] {
            let r = mine
                .rewritten
                .iter()
                .find(|r| r.path.ends_with(file))
                .unwrap_or_else(|| panic!("{file}: {:#?}", mine.rewritten));
            assert!(
                (135_000_000..=155_000_000).contains(&r.bytes),
                "{file}: {}",
                r.bytes
            );
            assert_eq!(r.size, 5_000_000);
            assert!(r.path.starts_with("C:\\"), "{}", r.path);
        }
    }
}
