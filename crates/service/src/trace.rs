//! Watch every file write for as long as the service runs.
use crate::{
    handles,
    sample_win::image,
    util::{from_wide, wide},
};
use ferrisetw::{
    parser::{Parser, Pointer},
    provider::{EventFilter, Provider},
    schema_locator::SchemaLocator,
    trace::{TraceProperties, TraceTrait, UserTrace},
    EventRecord,
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    mem,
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
    sight::Sight,
    tracefilter::WriteFilter,
};
use windows_sys::Win32::{
    Storage::FileSystem::{GetDriveTypeW, QueryDosDeviceW},
    System::Diagnostics::Etw::*,
};

/// The installer stops this session by name.
const SESSION: &str = "wearwarden-inspect";
const KERNEL_FILE: &str = "EDD08927-9CC4-4E65-B970-C2560FB5C289";
// FILEIO | CREATE | WRITE | RENAME_SETLINK_PATH
const FILE_KEYWORDS: u64 = 0x20 | 0x80 | 0x200 | 0x800;
const CREATE: u16 = 12;
const CLOSE: u16 = 14;
const WRITE: u16 = 16;
const RENAME: u16 = 27;
/// The keywords bring many more kinds, such as every read.
const FILE_EVENTS: [u16; 4] = [CREATE, CLOSE, WRITE, RENAME];
const KERNEL_PROCESS: &str = "22FB2CD6-0E7B-422B-A0C7-2FAD1FD0E716";
const PROCESS_KEYWORD: u64 = 0x10;
const START: u16 = 1;
const STOP: u16 = 2;

/// Windows' own "System" process.
const SYSTEM: u32 = 4;
const DRIVE_REMOTE: u32 = 4;
const LOOK_EVERY: Duration = Duration::from_secs(15);
/// Looks without a single event before the trace is taken to be dead, or a lookup to be stuck.
const TOO_MANY_LOOKS: u32 = 20;
/// Lookups that got stuck, each holding a thread, before no more are tried.
const MOST_STUCK: u32 = 3;
/// How often a name is looked for, at growing intervals.
const TRIES: u32 = 5;
/// The least time between restarts of a trace that keeps losing events.
const RESTART_AFTER: Duration = Duration::from_secs(300);
const RETRY_AFTER: Duration = Duration::from_secs(300);
/// Longest wait for Windows to say that the PC woke up.
const LONGEST_PAUSE: Duration = Duration::from_secs(600);
// These bound memory whatever programs do.
const MOST_NAMES: usize = 40_000;
const LONGEST_PATH: usize = 512;

pub enum Power {
    Suspend,
    Resume,
}

/// Where a write went.
enum Place {
    File(String),
    /// A file whose name is too long: its bytes count for the program only.
    Nameless,
    /// The network, a drive without a letter, or something that may not be a file at all.
    Elsewhere,
}

struct Open {
    place: Place,
    /// The process that opened it, or `SYSTEM` if that was not seen.
    by: u32,
}

/// Writes to a file that is not named yet.
struct Unnamed {
    program: Program,
    /// Bytes by hour.
    hours: BTreeMap<u32, u64>,
    end: u64,
    tries: u32,
    /// Looks to skip before trying again.
    wait: u32,
}

#[derive(Default)]
struct State {
    /// Counts sessions: events of an earlier one can still arrive late.
    session: u32,
    /// Open files by kernel object.
    names: HashMap<usize, Open>,
    unnamed: HashMap<usize, Unnamed>,
    /// Who a process id is, or `None` if it cannot be told.
    programs: HashMap<u32, Option<Program>>,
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
    /// `None` for part of a path, which says nothing without the folder it is in.
    fn place(&self, path: &str) -> Option<Place> {
        let path = dos_path(path, &self.drives);
        if path.as_bytes().get(1..3) == Some(b":\\") {
            return Some(if path.len() > LONGEST_PATH {
                Place::Nameless
            } else {
                Place::File(path)
            });
        }
        path.starts_with('\\').then_some(Place::Elsewhere)
    }

    fn file_event(&mut self, record: &EventRecord, locator: &SchemaLocator) {
        let Ok(schema) = locator.event_schema(record) else {
            return;
        };
        let p = Parser::create(record, &schema);
        let Some(object) = pointer(&p, "FileObject") else {
            return;
        };
        match record.event_id() {
            CREATE => {
                // Object addresses are used again, so what was known of this one is over.
                self.closed(object);
                if let Ok(name) = p.try_parse::<String>("FileName") {
                    if self.names.len() >= MOST_NAMES {
                        // Files still open are looked up again when next written.
                        self.names.clear();
                    }
                    if let Some(place) = self.place(&name) {
                        let by = record.process_id();
                        self.names.insert(object, Open { place, by });
                    }
                }
            }
            CLOSE => self.closed(object),
            WRITE => self.write(record.process_id(), object, &p),
            RENAME => {
                if let Ok(to) = p.try_parse::<String>("FilePath") {
                    let to = self.place(&to).unwrap_or(Place::Nameless);
                    let open = self.names.entry(object).or_insert(Open {
                        place: Place::Nameless,
                        by: SYSTEM,
                    });
                    if let (Place::File(from), Place::File(to)) = (&open.place, &to) {
                        self.meter.rename(from, to);
                    }
                    open.place = to;
                }
            }
            _ => {}
        }
    }

    fn process_event(&mut self, record: &EventRecord, locator: &SchemaLocator) {
        let Ok(schema) = locator.event_schema(record) else {
            return;
        };
        let p = Parser::create(record, &schema);
        let Ok(pid) = p.try_parse::<u32>("ProcessID") else {
            return;
        };
        // Windows uses ids again, so whoever had this one is gone.
        self.programs.remove(&pid);
        if record.event_id() == START {
            if let Ok(image) = p.try_parse::<String>("ImageName") {
                if image.starts_with('\\') && image.len() <= LONGEST_PATH {
                    let image = dos_path(&image, &self.drives);
                    self.programs.insert(pid, Some(image.into()));
                }
            }
        }
    }

    fn closed(&mut self, object: usize) {
        self.names.remove(&object);
        self.filter.closed(object);
        // Without a name it may have been a pipe, which is no wear.
        self.unnamed.remove(&object);
    }

    fn write(&mut self, pid: u32, object: usize, p: &Parser) {
        let (Ok(size), Ok(offset), Ok(flags)) = (
            p.try_parse::<u32>("IOSize"),
            p.try_parse::<u64>("ByteOffset"),
            p.try_parse::<u32>("IOFlags"),
        ) else {
            return;
        };
        if !self.filter.accept(object, offset, size, flags) {
            return;
        }
        let open = self.names.get(&object);
        // Windows does the writing itself when a program has it copy a file.
        let pid = if pid == SYSTEM {
            open.map_or(pid, |o| o.by)
        } else {
            pid
        };
        let program = self
            .programs
            .entry(pid)
            .or_insert_with(|| image(pid).map(Program::from));
        let Some(program) = program.clone() else {
            return;
        };
        let bytes = u64::from(size);
        // Negative offsets stand for "at the end" and "where the file was left".
        let end = i64::try_from(offset)
            .is_ok()
            .then(|| offset.saturating_add(bytes));
        match open.map(|o| &o.place) {
            Some(Place::File(path)) => self.meter.write(&program, path, bytes, end, self.hour),
            Some(Place::Nameless) => self.meter.wrote(&program, bytes),
            Some(Place::Elsewhere) => {}
            None => {
                let known = self.unnamed.get(&object);
                if known.is_some_and(|u| u.program != program) {
                    return;
                }
                if known.is_none() && self.unnamed.len() >= MOST_NAMES {
                    self.lost = true;
                    return;
                }
                let u = self.unnamed.entry(object).or_insert(Unnamed {
                    program,
                    hours: BTreeMap::new(),
                    end: 0,
                    tries: 0,
                    wait: 0,
                });
                *u.hours.entry(self.hour).or_default() += bytes;
                u.end = u.end.max(end.unwrap_or(u.end.saturating_add(bytes)));
            }
        }
    }

    /// Files whose name is to be looked for now.
    fn nameless(&mut self) -> HashSet<usize> {
        let mut due = HashSet::new();
        for (object, u) in &mut self.unnamed {
            if u.wait == 0 {
                due.insert(*object);
            }
            u.wait = u.wait.saturating_sub(1);
        }
        due
    }

    fn learn(&mut self, found: Found) {
        let Some(mut names) = found.names else {
            return;
        };
        for object in found.asked {
            if let Some(name) = names.remove(&object) {
                let place = self.place(&name).unwrap_or(Place::Elsewhere);
                // Without it here, the object is another file by now.
                if let Some(u) = self.unnamed.remove(&object) {
                    for (hour, bytes) in u.hours {
                        match &place {
                            Place::File(path) => {
                                self.meter.write(&u.program, path, bytes, Some(u.end), hour);
                            }
                            Place::Nameless => self.meter.wrote(&u.program, bytes),
                            Place::Elsewhere => {}
                        }
                    }
                    self.names.insert(object, Open { place, by: SYSTEM });
                }
            } else if let Some(u) = self.unnamed.get_mut(&object) {
                u.tries += 1;
                u.wait = 1 << u.tries;
                if u.tries >= TRIES {
                    self.give_up(object);
                }
            }
        }
    }

    fn give_up(&mut self, object: usize) {
        if self.unnamed.contains_key(&object) {
            self.closed(object);
            let open = Open {
                place: Place::Elsewhere,
                by: SYSTEM,
            };
            self.names.insert(object, open);
        }
    }

    /// What was known about open files and processes is no longer certain.
    fn forget(&mut self) {
        self.names.clear();
        self.unnamed.clear();
        self.programs.clear();
        self.filter = WriteFilter::default();
    }
}

struct Found {
    asked: HashSet<usize>,
    /// `None` if Windows gave no list of open files.
    names: Option<HashMap<usize, String>>,
}

/// Finds names of files that were already open. That can hang, so it is done apart.
#[derive(Default)]
struct Namer {
    lookup: Lookup<Found>,
    asked: HashSet<usize>,
    looks: u32,
    stuck: u32,
}

impl Namer {
    fn look(&mut self, watch: &Watch) {
        if !self.lookup.busy() {
            let asked = watch.state().nameless();
            if self.stuck >= MOST_STUCK {
                let mut s = watch.state();
                asked.into_iter().for_each(|object| s.give_up(object));
                return;
            }
            if asked.is_empty() {
                return;
            }
            self.asked.clone_from(&asked);
            self.lookup.start(move || Found {
                names: handles::names(&asked),
                asked,
            });
        }
        if let Some(found) = self.lookup.take(Duration::from_secs(1)) {
            watch.state().learn(found);
        }
        self.looks = if self.lookup.busy() { self.looks + 1 } else { 0 };
        if self.looks >= TOO_MANY_LOOKS {
            recorder::fault(Code::Trace, None);
            self.stuck += 1;
            self.looks = 0;
            self.lookup = Lookup::default();
            let mut s = watch.state();
            self.asked.drain().for_each(|object| s.give_up(object));
        }
    }
}

impl Watch {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// What programs wrote since the last call, and whether some of it was missed. What was written
    /// before the hour `since` no longer matters.
    pub fn drain(&self, since: u32) -> (Vec<Drained>, bool) {
        let mut s = self.state();
        s.hour = hour();
        (s.meter.drain(since), mem::take(&mut s.lost))
    }

    /// Keep watching. Returns only if `power` closes, when the service is ending.
    pub fn run(&self, power: &Receiver<Power>) {
        let mut namer = Namer::default();
        // Kept from one trace to the next: a new one can be as blind as the last.
        let mut sight = Sight::default();
        loop {
            match self.session(power, &mut namer, &mut sight) {
                Ok(true) => {}
                Ok(false) => return,
                Err(()) => {
                    self.state().lost = true;
                    recorder::fault(Code::Trace, None);
                    recorder::set_working("trace", false);
                    let ending = match power.recv_timeout(RETRY_AFTER) {
                        Ok(Power::Suspend) => wait_for_resume(power),
                        Ok(Power::Resume) | Err(RecvTimeoutError::Timeout) => false,
                        Err(RecvTimeoutError::Disconnected) => true,
                    };
                    if ending {
                        return;
                    }
                }
            }
        }
    }

    /// A provider that reports only these events, to `heard`.
    fn provider(
        &self,
        guid: &str,
        keywords: u64,
        events: &'static [u16],
        heard: fn(&mut State, &EventRecord, &SchemaLocator),
    ) -> Provider {
        let shared = self.clone();
        let session = self.state().session;
        Provider::by_guid(guid)
            .any(keywords)
            .add_filter(EventFilter::ByEventIds(events.to_vec()))
            .add_callback(move |record: &EventRecord, locator: &SchemaLocator| {
                // Where Windows does not filter, most events are of other kinds.
                if events.contains(&record.event_id()) {
                    let mut s = shared.state();
                    if s.session == session {
                        heard(&mut s, record, locator);
                    }
                }
            })
            .build()
    }

    /// One trace, until it should be started again. `false` when the service is ending.
    fn session(&self, power: &Receiver<Power>, namer: &mut Namer, sight: &mut Sight) -> Result<bool, ()> {
        handles::enable_debug_privilege();
        stop_stale();
        {
            let mut s = self.state();
            s.session += 1;
            s.forget();
            s.drives = drives();
            s.hour = hour();
        }
        let trace = UserTrace::new()
            .named(SESSION.to_string())
            .set_trace_properties(TraceProperties {
                buffer_size: 256,
                min_buffer: 32,
                max_buffer: 96,
                ..Default::default()
            })
            .enable(self.provider(KERNEL_FILE, FILE_KEYWORDS, &FILE_EVENTS, State::file_event))
            .enable(self.provider(
                KERNEL_PROCESS,
                PROCESS_KEYWORD,
                &[START, STOP],
                State::process_event,
            ))
            .start_and_process()
            .map_err(|_| ())?;
        recorder::set_working("trace", !sight.blind());
        let started = Instant::now();
        let mut lost_before = 0;
        let (mut handled, mut silent) = (0, 0);
        loop {
            match power.recv_timeout(LOOK_EVERY) {
                Ok(Power::Suspend) => {
                    // Windows would go on queuing events, on disk once memory is full.
                    let _ = trace.stop();
                    recorder::debug("trace paused", 1);
                    return Ok(!wait_for_resume(power));
                }
                Ok(Power::Resume) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    let _ = trace.stop();
                    return Ok(false);
                }
            }
            // Only a session that was stopped from outside cannot be asked.
            let lost = events_lost().ok_or(())?;
            let seen = trace.events_handled();
            let was_blind = sight.blind();
            sight.look((seen - handled) as u64, lost.saturating_sub(lost_before));
            if sight.blind() != was_blind {
                recorder::set_working("trace", was_blind);
                if !was_blind {
                    recorder::fault(Code::Trace, None);
                }
            }
            if lost > lost_before {
                recorder::debug("events lost", lost - lost_before);
                recorder::debug("events seen", (seen - handled) as u64);
                lost_before = lost;
                let mut s = self.state();
                s.lost = true;
                // An open file may have been missed, and its object now be another file.
                s.forget();
                drop(s);
                if started.elapsed() >= RESTART_AFTER {
                    let _ = trace.stop();
                    return Ok(true);
                }
            }
            silent = if seen == handled { silent + 1 } else { 0 };
            handled = seen;
            if silent >= TOO_MANY_LOOKS {
                // Dead, or nothing is going on: starting again does no harm either way.
                recorder::debug("trace went silent", 1);
                let _ = trace.stop();
                return Ok(true);
            }
            {
                let mut s = self.state();
                s.drives = drives();
                s.hour = hour();
                s.programs.retain(|_, p| p.is_some());
            }
            namer.look(self);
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

/// Drives with letters, apart from network shares.
fn drives() -> Vec<(String, String)> {
    (b'A'..=b'Z')
        .filter_map(|letter| {
            let drive = format!("{}:", letter as char);
            let root = wide(format!("{drive}\\"));
            if unsafe { GetDriveTypeW(root.as_ptr()) } == DRIVE_REMOTE {
                return None;
            }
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
        fs,
        io::{Seek, Write},
        path::Path,
        process::{Command, Stdio},
        ptr,
        sync::mpsc,
        thread,
    };
    use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;

    fn replace(old: &Path, new: &Path) {
        let [old, new] = [old, new].map(|p| wide(p.to_str().unwrap()));
        let done = unsafe {
            ReplaceFileW(
                old.as_ptr(),
                new.as_ptr(),
                ptr::null(),
                0,
                ptr::null(),
                ptr::null(),
            )
        };
        assert_ne!(done, 0, "{}", std::io::Error::last_os_error());
    }

    /// Needs admin rights.
    #[test]
    fn follows_files_however_they_are_written() {
        const TIMES: u64 = 30;
        const CHUNK: u64 = 2_000_000;
        let dir = std::env::temp_dir().join("ww-trace-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = |name: &str| dir.join(name);
        let chunk = vec![7u8; CHUNK as usize];
        let mut held = fs::File::create(file("held.db")).unwrap();
        held.write_all(&chunk).unwrap();
        let mut log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file("added.log"))
            .unwrap();
        fs::write(file("replaced.json"), &chunk).unwrap();
        let watch = Watch::default();
        let (power, events) = mpsc::channel();
        let running = watch.clone();
        let tracer = thread::spawn(move || running.run(&events));
        thread::sleep(Duration::from_secs(3));
        for _ in 0..TIMES {
            fs::write(file("index.tmp"), &chunk).unwrap();
            fs::rename(file("index.tmp"), file("index.json")).unwrap();
            fs::write(file("replaced.tmp"), &chunk).unwrap();
            replace(&file("replaced.json"), &file("replaced.tmp"));
            fs::copy(file("index.json"), file("copied.json")).unwrap();
            held.rewind().unwrap();
            held.write_all(&chunk).unwrap();
            held.flush().unwrap();
            log.write_all(&chunk).unwrap();
            let mut later = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(file("reopened.log"))
                .unwrap();
            later.write_all(&chunk).unwrap();
            thread::sleep(Duration::from_millis(300));
        }
        // Known from the moment it starts, though it never writes.
        let mut idle = Command::new("ping")
            .args(["-n", "5", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        thread::sleep(Duration::from_secs(3));
        let started = watch.state().programs.get(&idle.id()).cloned();
        idle.wait().unwrap();
        // Gone before anyone could ask who it was.
        let script = "[IO.File]::WriteAllBytes('short.bin', (New-Object byte[] 5000000))";
        let short = Command::new("powershell")
            .args(["-NoProfile", "-Command", script])
            .current_dir(&dir)
            .status()
            .unwrap();
        assert!(short.success());
        thread::sleep(LOOK_EVERY * 3);
        let (drained, lost) = watch.drain(0);
        let open = watch.state().names.len();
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
        drop((held, log));
        fs::remove_dir_all(&dir).unwrap();

        assert!(!lost);
        assert!(open < 5_000, "closed files are forgotten: {open}");
        let me = std::env::current_exe().unwrap().to_string_lossy().to_lowercase();
        let mine = drained
            .iter()
            .find(|d| d.program.to_lowercase() == me)
            .unwrap_or_else(|| panic!("{drained:#?}"));
        assert!(mine.written >= CHUNK * TIMES * 6, "{}", mine.written);
        let started = started.flatten().map(|p| p.to_lowercase());
        assert_eq!(started.as_deref(), Some(r"c:\windows\system32\ping.exe"));
        let short = drained
            .iter()
            .find(|d| d.program.to_lowercase().ends_with(r"\powershell.exe"));
        assert!(short.is_some_and(|d| d.written >= 5_000_000), "{drained:#?}");
        for name in ["index.json", "replaced.json", "copied.json", "held.db"] {
            let found: Vec<_> = mine
                .rewritten
                .iter()
                .filter(|r| r.path.to_lowercase().starts_with("c:\\") && r.path.ends_with(name))
                .collect();
            let bytes: u64 = found.iter().map(|r| r.bytes).sum();
            assert_eq!(bytes, CHUNK * TIMES, "{name}: {:#?}", mine.rewritten);
            assert!(found.iter().all(|r| r.size == CHUNK));
        }
        assert!(
            !mine.rewritten.iter().any(|r| r.path.ends_with(".log")),
            "adding to a file is not rewriting: {:#?}",
            mine.rewritten
        );
    }

    #[test]
    fn only_files_on_drives_with_letters_are_followed() {
        let s = State {
            drives: vec![(r"\Device\HarddiskVolume3".into(), "C:".into())],
            ..State::default()
        };
        let long = format!(r"\Device\HarddiskVolume3\{}", "x".repeat(LONGEST_PATH));
        assert!(matches!(s.place(r"\Device\HarddiskVolume3\x"), Some(Place::File(p)) if p == r"C:\x"));
        assert!(matches!(s.place(&long), Some(Place::Nameless)));
        let far = long.replace("HarddiskVolume3", "Mup");
        assert!(matches!(s.place(&far), Some(Place::Elsewhere)));
        assert!(matches!(s.place(r"\Device\Mup\server\x"), Some(Place::Elsewhere)));
        assert!(s.place("part.txt").is_none());
    }
    #[test]
    fn what_has_no_name_may_be_a_pipe_and_does_not_count() {
        let mut s = State::default();
        let unnamed = |bytes| Unnamed {
            program: "a".into(),
            hours: BTreeMap::from([(1, bytes)]),
            end: 0,
            tries: 0,
            wait: 0,
        };
        s.unnamed.insert(1, unnamed(3_000_000));
        s.unnamed.insert(2, unnamed(2_000_000));
        s.closed(2);
        let mut asked = 0;
        for _ in 0..100 {
            let due = s.nameless();
            if !due.is_empty() {
                asked += 1;
                // No list at all says nothing about the file.
                s.learn(Found {
                    asked: due.clone(),
                    names: None,
                });
                s.learn(Found {
                    asked: due,
                    names: Some(HashMap::new()),
                });
            }
        }
        assert_eq!(asked, TRIES);
        assert!(s.unnamed.is_empty() && matches!(s.names[&1].place, Place::Elsewhere));
        assert!(s.meter.drain(0).is_empty());
    }
    #[test]
    fn writes_before_a_name_was_found_keep_their_hour() {
        let mut s = State {
            hour: 9,
            ..State::default()
        };
        let hours = BTreeMap::from([(7, 30_000_000), (8, 20_000_000)]);
        s.unnamed.insert(
            1,
            Unnamed {
                program: "a".into(),
                hours,
                end: 1_000_000,
                tries: 0,
                wait: 0,
            },
        );
        s.learn(Found {
            asked: HashSet::from([1]),
            names: Some(HashMap::from([(1, r"C:\x.db".into())])),
        });
        let drained = s.meter.drain(0);
        let found: Vec<_> = drained[0].rewritten.iter().map(|r| (r.hour, r.bytes)).collect();
        assert_eq!(found, [(7, 30_000_000), (8, 20_000_000)]);
    }
}
