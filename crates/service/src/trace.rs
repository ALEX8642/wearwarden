//! Trace which files some processes write to, for a limited time.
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
    mem,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use wearwarden_core::{
    diag::Code,
    lookup::Lookup,
    paths::dos_path,
    recorder,
    rewrite::FileEvent,
    tracefilter::{Totals, WriteFilter},
};
use windows_sys::Win32::{Storage::FileSystem::QueryDosDeviceW, System::Diagnostics::Etw::*};

const SESSION: &str = "wearwarden-inspect";
const KERNEL_FILE: &str = "EDD08927-9CC4-4E65-B970-C2560FB5C289";
// FILENAME | FILEIO | CREATE | WRITE | RENAME_SETLINK_PATH
const KEYWORDS: u64 = 0x10 | 0x20 | 0x80 | 0x200 | 0x800;
const LONGEST: Duration = Duration::from_secs(600);
const NAME_EVERY: Duration = Duration::from_secs(5);
/// Bounds memory if a process touches a vast number of files.
const MOST_NAMES: usize = 50_000;

#[derive(Default)]
struct State {
    pids: Vec<u32>,
    names: HashMap<usize, String>,
    by_key: HashMap<usize, String>,
    filter: WriteFilter,
    totals: Totals,
    /// Writes to files not yet named: object to (bytes, end offset).
    unnamed: HashMap<usize, (u64, u64)>,
}

fn pointer(p: &Parser, field: &str) -> Option<usize> {
    p.try_parse::<Pointer>(field).ok().map(|v| *v)
}

impl State {
    fn event(&mut self, record: &EventRecord, locator: &SchemaLocator) {
        let id = record.event_id();
        let ours = self.pids.contains(&record.process_id());
        // Names can arrive from any process; writes and renames only matter from ours.
        if !matches!(id, 10 | 12) && !(ours && matches!(id, 16 | 27)) {
            return;
        }
        let Ok(schema) = locator.event_schema(record) else {
            return;
        };
        let p = Parser::create(record, &schema);
        match id {
            10 if self.by_key.len() < MOST_NAMES => {
                if let (Some(k), Ok(n)) = (pointer(&p, "FileKey"), p.try_parse::<String>("FileName")) {
                    self.by_key.insert(k, n);
                }
            }
            12 => {
                // A new open reuses object addresses, so always replace.
                if let (Some(o), Ok(n)) = (pointer(&p, "FileObject"), p.try_parse::<String>("FileName")) {
                    if self.names.len() >= MOST_NAMES {
                        self.names.clear();
                    }
                    self.names.insert(o, n);
                }
            }
            16 => {
                let (Some(object), Ok(size), Ok(offset), Ok(flags)) = (
                    pointer(&p, "FileObject"),
                    p.try_parse::<u32>("IOSize"),
                    p.try_parse::<u64>("ByteOffset"),
                    p.try_parse::<u32>("IOFlags"),
                ) else {
                    return;
                };
                if !self.filter.accept(object, offset, size, flags) {
                    return;
                }
                let end = offset.saturating_add(size.into());
                let name = self
                    .names
                    .get(&object)
                    .or_else(|| pointer(&p, "FileKey").and_then(|k| self.by_key.get(&k)));
                match name {
                    Some(n) => self.totals.write(n, size.into(), end),
                    None if self.unnamed.len() >= MOST_NAMES && !self.unnamed.contains_key(&object) => {}
                    None => {
                        let u = self.unnamed.entry(object).or_default();
                        u.0 += u64::from(size);
                        u.1 = u.1.max(end);
                    }
                }
            }
            27 => {
                if let (Some(o), Ok(to)) = (pointer(&p, "FileObject"), p.try_parse::<String>("FilePath")) {
                    if let Some(from) = self.names.get(&o) {
                        self.totals.rename(from, &to);
                    }
                }
            }
            _ => {}
        }
    }

    fn add_names(&mut self, found: HashMap<usize, String>) {
        for (object, name) in found {
            if let Some((bytes, end)) = self.unnamed.remove(&object) {
                self.totals.write(&name, bytes, end);
            }
            // An open seen since the lookup began is newer.
            self.names.entry(object).or_insert(name);
        }
    }
}

/// Stop a session left behind by a crash or a kill. It would otherwise run until reboot.
pub fn stop_stale() {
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
        ControlTraceW(
            mem::zeroed(),
            wide(SESSION).as_ptr(),
            &mut props.p,
            EVENT_TRACE_CONTROL_STOP,
        );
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

/// Record the writes `pids` make for up to `limit`. One trace at a time.
pub fn inspect(pids: &[u32], limit: Duration) -> Result<Vec<FileEvent>, String> {
    handles::enable_debug_privilege();
    stop_stale();
    let state = Arc::new(Mutex::new(State {
        pids: pids.to_vec(),
        ..State::default()
    }));
    let shared = state.clone();
    let provider = Provider::by_guid(KERNEL_FILE)
        .any(KEYWORDS)
        .add_callback(move |r: &EventRecord, l: &SchemaLocator| {
            if let Ok(mut s) = shared.lock() {
                s.event(r, l);
            }
        })
        .build();
    let trace = UserTrace::new()
        .named(SESSION.to_string())
        .set_trace_properties(TraceProperties {
            buffer_size: 512,
            min_buffer: 64,
            max_buffer: 256,
            ..Default::default()
        })
        .enable(provider)
        .start_and_process()
        .map_err(|e| format!("{e:?}"))?;
    let end = Instant::now() + limit.min(LONGEST);
    // Looking up names is slow and could hang, so it runs apart and without the lock: events
    // that arrive while the lock is held are lost.
    let mut lookup = Lookup::default();
    let add = |found| {
        if let (Some(found), Ok(mut s)) = (found, state.lock()) {
            s.add_names(found);
        }
    };
    while Instant::now() < end {
        thread::sleep(NAME_EVERY.min(end.saturating_duration_since(Instant::now())));
        add(lookup.take(Duration::ZERO));
        // Name files while their handles are still open.
        let wanted: HashSet<usize> = state
            .lock()
            .map(|s| s.unnamed.keys().copied().collect())
            .unwrap_or_default();
        if !wanted.is_empty() {
            let pids = pids.to_vec();
            lookup.start(move || handles::names(&pids, &wanted));
            add(lookup.take(Duration::from_secs(1)));
        }
    }
    add(lookup.take(NAME_EVERY));
    if lookup.busy() {
        recorder::fault(Code::Trace, None);
    }
    trace.stop().map_err(|e| format!("{e:?}"))?;
    let mut s = state.lock().map_err(|_| "trace state lost".to_string())?;
    let mut totals = mem::take(&mut s.totals);
    for (i, (bytes, end)) in mem::take(&mut s.unnamed).into_values().enumerate() {
        totals.write(&format!("(unnamed file {})", i + 1), bytes, end);
    }
    let drives = drives();
    Ok(totals
        .into_events()
        .into_iter()
        .map(|event| match event {
            FileEvent::Write {
                path,
                bytes,
                end_offset,
            } => {
                let path = dos_path(&path, &drives);
                // The file may be far bigger than the part written during the trace.
                let length = std::fs::metadata(&path).map_or(0, |m| m.len());
                FileEvent::Write {
                    path,
                    bytes,
                    end_offset: end_offset.max(length),
                }
            }
            other => other,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        io::{Seek, Write},
    };
    use wearwarden_core::rewrite::find_rewrites;

    /// Needs admin rights.
    #[test]
    fn finds_temp_file_rewrites_and_names_files_opened_earlier() {
        let dir = std::env::temp_dir().join("ww-trace-test");
        fs::create_dir_all(&dir).unwrap();
        let chunk = vec![7u8; 5_000_000];
        let mut held = fs::File::create(dir.join("held.log")).unwrap();
        held.write_all(&chunk).unwrap();
        let d = dir.clone();
        let writer = thread::spawn(move || {
            thread::sleep(Duration::from_secs(3));
            for _ in 0..30 {
                fs::write(d.join("index.tmp"), &chunk).unwrap();
                fs::rename(d.join("index.tmp"), d.join("index.json")).unwrap();
                held.rewind().unwrap();
                held.write_all(&chunk).unwrap();
                held.flush().unwrap();
                thread::sleep(Duration::from_millis(300));
            }
            held
        });
        let events = inspect(&[std::process::id()], Duration::from_secs(20)).unwrap();
        drop(writer.join().unwrap());
        let found = find_rewrites(&events);
        fs::remove_dir_all(&dir).unwrap();
        for file in ["index.json", "held.log"] {
            let r = found
                .iter()
                .find(|r| r.path.ends_with(file))
                .unwrap_or_else(|| panic!("{file}: {found:#?}"));
            assert!(
                (140_000_000..=160_000_000).contains(&r.written),
                "{file}: {}",
                r.written
            );
            assert!(r.path.starts_with("C:\\"), "{}", r.path);
        }
    }
}
