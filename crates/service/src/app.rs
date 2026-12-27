//! Wires the engine to Windows: one thread owns the engine and hears from a timer, the pipe,
//! the tracer and the service manager.
use crate::{config, defaults, drive_win, pipe, prepare, sample_win, secure, signer, trace};
use std::{
    collections::HashMap,
    ffi::OsString,
    fs::OpenOptions,
    io::Read,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{mpsc, OnceLock},
    thread,
    time::{Duration, SystemTime},
};
use wearwarden_core::{
    day::day_number,
    diag::Code,
    engine::{Engine, Inspect},
    guard::is_local_file_path,
    protocol::{Request, Response, Status},
    recorder,
    rewrite::FileEvent,
    store::Store,
    update::verify_update,
};
use windows_service::{
    define_windows_service,
    service::*,
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
};
use windows_sys::Win32::{
    Foundation::SYSTEMTIME,
    Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, SECURITY_IDENTIFICATION},
    System::SystemInformation::GetLocalTime,
};

const SERVICE: &str = "WearWarden";

pub enum Message {
    Tick,
    Request(Request, mpsc::Sender<Response>),
    Inspected(Inspect, Vec<FileEvent>),
    Save,
    Stop,
}

struct Options {
    data: PathBuf,
    tick: Duration,
    inspect: Duration,
    user_sid: Option<String>,
}

fn options(args: &[String]) -> Options {
    let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1));
    let seconds =
        |flag, default| Duration::from_secs(value(flag).and_then(|v| v.parse().ok()).unwrap_or(default));
    Options {
        data: value("--data").map_or_else(config::data_dir, PathBuf::from),
        tick: seconds("--tick", 60),
        inspect: seconds("--inspect-seconds", 600),
        user_sid: value("--user-sid").cloned(),
    }
}

pub fn run(args: Vec<String>) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("--publisher") => {
            let path = args.get(1).ok_or("usage: --publisher <file>")?;
            println!(
                "{}",
                signer::publisher(Path::new(path)).unwrap_or_else(|| "(unsigned)".into())
            );
            Ok(())
        }
        Some("--prepare") => {
            let silent_updates = args.iter().any(|a| a == "--silent-updates");
            prepare::prepare(&options(&args).data, silent_updates)
        }
        Some("--console") => {
            let (tx, rx) = mpsc::channel();
            engine_loop(options(&args), tx, rx)
        }
        _ => service_dispatcher::start(SERVICE, ffi_main).map_err(|e| e.to_string()),
    }
}

define_windows_service!(ffi_main, service_main);

fn service_main(_: Vec<OsString>) {
    let (tx, rx) = mpsc::channel();
    let control = tx.clone();
    static STATUS: OnceLock<service_control_handler::ServiceStatusHandle> = OnceLock::new();
    let handler = move |event| match event {
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        ServiceControl::Stop | ServiceControl::Preshutdown => {
            let _ = control.send(Message::Stop);
            ServiceControlHandlerResult::NoError
        }
        // Sleep and hibernate only: battery and charger changes are frequent.
        ServiceControl::PowerEvent(PowerEventParam::Suspend) => {
            let _ = control.send(Message::Save);
            ServiceControlHandlerResult::NoError
        }
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let Ok(status) = service_control_handler::register(SERVICE, handler) else {
        return;
    };
    let status = STATUS.get_or_init(|| status);
    let report = |state, accept, code| {
        let _ = status.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: accept,
            exit_code: ServiceExitCode::Win32(code),
            checkpoint: 0,
            wait_hint: Duration::default(),
            process_id: None,
        });
    };
    let accept =
        ServiceControlAccept::STOP | ServiceControlAccept::PRESHUTDOWN | ServiceControlAccept::POWER_EVENT;
    report(ServiceState::Running, accept, 0);
    let result = engine_loop(options(&[]), tx, rx);
    report(
        ServiceState::Stopped,
        ServiceControlAccept::empty(),
        u32::from(result.is_err()),
    );
}

fn today() -> u32 {
    let mut now: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut now) };
    day_number(now.wYear.into(), now.wMonth.into(), now.wDay.into())
}

/// Signature checks are slow, so each file is checked once until it changes.
#[derive(Default)]
struct Publishers(HashMap<(PathBuf, Option<SystemTime>), Option<String>>);

impl Publishers {
    fn of(&mut self, path: &Path) -> Option<String> {
        let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        self.0
            .entry((path.to_path_buf(), modified))
            .or_insert_with(|| signer::publisher(path))
            .clone()
    }
}

fn engine_loop(
    options: Options,
    tx: mpsc::Sender<Message>,
    rx: mpsc::Receiver<Message>,
) -> Result<(), String> {
    if options.data == config::data_dir() {
        // The installer makes this folder. Anything else in its place is not to be trusted.
        secure::check_folder(&options.data)?;
    } else {
        // A --data folder is for testing from a console.
        std::fs::create_dir_all(&options.data).map_err(|e| e.to_string())?;
    }
    recorder::start(&options.data, true);
    recorder::install_panic_hook();
    let config = config::load(&options.data).unwrap_or_else(|| {
        recorder::fault(Code::Config, None);
        config::Config::default()
    });
    let store = Store::open(&options.data.join("history.db")).map_err(|e| {
        recorder::fault(Code::History, None);
        recorder::stop();
        e.to_string()
    })?;
    let mut engine = Engine::new(store, defaults::exclusions());

    let timer = tx.clone();
    let period = options.tick;
    thread::spawn(move || {
        while timer.send(Message::Tick).is_ok() {
            thread::sleep(period);
        }
    });

    let (jobs, queue) = mpsc::channel::<Inspect>();
    let results = tx.clone();
    let limit = options.inspect;
    trace::stop_stale();
    thread::spawn(move || {
        recorder::supervise("trace", || {
            for job in &queue {
                recorder::debug("trace of processes", job.pids.len() as u64);
                // It may have waited behind other traces.
                let (_held, pids) = sample_win::hold(&job.pids);
                let events = if pids.is_empty() {
                    Vec::new()
                } else {
                    trace::inspect(&pids, limit).unwrap_or_else(|_| {
                        recorder::fault(Code::Trace, None);
                        Vec::new()
                    })
                };
                recorder::debug("trace events", events.len() as u64);
                if results.send(Message::Inspected(job, events)).is_err() {
                    break;
                }
            }
        });
    });

    let requests = tx.clone();
    let sid = options.user_sid.unwrap_or(config.user_sid);
    engine.set_profile(secure::profile_of(&sid));
    engine.start_ids_at(
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(1, |d| d.as_secs()),
    );
    thread::spawn(move || {
        let mut answer = |request| {
            let (reply, answer) = mpsc::channel();
            if requests.send(Message::Request(request, reply)).is_err() {
                return Response::Error("stopping".into());
            }
            answer
                .recv()
                .unwrap_or_else(|_| Response::Error("stopping".into()))
        };
        recorder::supervise("pipe", || {
            if let Err(e) = pipe::serve(pipe::NAME, &sid, &mut answer) {
                recorder::fault(Code::Pipe, e.raw_os_error());
                // A name still held takes a moment to come free.
                thread::sleep(Duration::from_secs(5));
            }
        });
    });
    recorder::set_working("sampling", true);

    let mut publishers = Publishers::default();
    for message in rx {
        match message {
            Message::Tick => {
                let found = sample_win::sample(&mut |p| publishers.of(p));
                recorder::debug("processes sampled", found.len() as u64);
                let (samples, paths): (Vec<_>, Vec<_>) = found.into_iter().unzip();
                let jobs_now = engine.tick(today(), &samples);
                if !jobs_now.is_empty() {
                    engine.set_drive_total(drive_win::system_drive_written());
                }
                for job in jobs_now {
                    println!("inspecting {}", job.app.program);
                    recorder::debug("inspecting", 1);
                    let at = samples.iter().position(|s| s.app == job.app);
                    if let Some(at) = at.filter(|_| engine.needs_version(&job.app)) {
                        if let Some(version) = signer::version(&paths[at]) {
                            engine.set_version(job.app.clone(), version);
                        }
                    }
                    let _ = jobs.send(job);
                }
            }
            Message::Inspected(job, events) => engine.inspected(&job, events),
            Message::Request(Request::GetStatus, reply) => {
                let _ = reply.send(Response::Status(Status {
                    version: env!("CARGO_PKG_VERSION").into(),
                    parts: recorder::parts(),
                    errors: recorder::errors(),
                    debug_log: recorder::debug_tail(8000),
                }));
            }
            Message::Request(Request::SetDebug(on), reply) => {
                recorder::set_debug(on);
                let _ = reply.send(Response::Ok);
            }
            Message::Request(Request::SilentUpdates, reply) => {
                let _ = reply.send(Response::Flag(config.silent_updates && release_key().is_some()));
            }
            Message::Request(
                Request::Update {
                    package,
                    signature,
                    version,
                },
                reply,
            ) => {
                if !config.silent_updates {
                    let _ = reply.send(Response::Error("silent updates are off".into()));
                    continue;
                }
                // File work must not stall sampling.
                let data = options.data.clone();
                thread::spawn(move || {
                    let done = install(&data, &package, &signature, &version);
                    // One answer for every failure: it must not describe files the caller cannot see.
                    let failed = |e| {
                        eprintln!("update refused: {e}");
                        recorder::fault(Code::Update, None);
                        Response::Error("update refused".into())
                    };
                    let _ = reply.send(done.map_or_else(failed, |()| Response::Ok));
                });
            }
            Message::Request(request, reply) => {
                let _ = reply.send(engine.handle(request, today()));
            }
            Message::Save => {
                engine.save();
            }
            Message::Stop => break,
        }
        if let Some(code) = engine.take_fault() {
            recorder::fault(code, None);
        }
        recorder::flush_due();
    }
    engine.save();
    // A trace may be mid-way; do not leave its session behind.
    trace::stop_stale();
    recorder::stop();
    Ok(())
}

/// The release key, fixed when the program is built. Without one, updates are refused.
fn release_key() -> Option<[u8; 32]> {
    let hex = option_env!("WEARWARDEN_UPDATE_KEY")?;
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .filter_map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect();
    bytes.try_into().ok()
}

/// Read the package the tray named, without letting it point SYSTEM anywhere unexpected.
fn read_package(package: &str) -> Result<Vec<u8>, String> {
    const LARGEST: u64 = 100_000_000;
    if !is_local_file_path(package) {
        return Err("not a local file path".into());
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(package)
        .map_err(|e| e.to_string())?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("not a plain file".into());
    }
    let mut bytes = Vec::new();
    file.take(LARGEST + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LARGEST {
        return Err("package too large".into());
    }
    Ok(bytes)
}

/// Verify a private copy, then run that copy: the original could be swapped after checking.
fn install(data: &Path, package: &str, signature: &[u8], version: &str) -> Result<(), String> {
    let key = release_key().ok_or("this build has no release key")?;
    let bytes = read_package(package)?;
    verify_update(&bytes, signature, &key, version, env!("CARGO_PKG_VERSION"))
        .map_err(|e| format!("{e:?}"))?;
    let copy = data.join("update-setup.exe");
    std::fs::write(&copy, &bytes).map_err(|e| e.to_string())?;
    std::process::Command::new(copy)
        .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}
