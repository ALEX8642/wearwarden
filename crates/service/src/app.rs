//! Wires the engine to Windows: one thread owns the engine and hears from a timer, the pipe,
//! the tracer and the service manager.
use crate::{
    config, defaults, drive_win, pipe, prepare, secure, signer,
    trace::{self, Power, Watch},
};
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
    engine::{Activity, Engine, Facts},
    guard::is_local_file_path,
    meter::Drained,
    protocol::{Request, Response, Status},
    recorder,
    sample::AppKey,
    store::{error_number, Store},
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
    Save,
    Stop,
}

struct Options {
    data: PathBuf,
    tick: Duration,
    user_sid: Option<String>,
}

fn options(args: &[String]) -> Options {
    let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1));
    let seconds =
        |flag, default| Duration::from_secs(value(flag).and_then(|v| v.parse().ok()).unwrap_or(default));
    Options {
        data: value("--data").map_or_else(config::data_dir, PathBuf::from),
        tick: seconds("--tick", 60),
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
            let (_awake, power) = mpsc::channel();
            engine_loop(options(&args), tx, rx, power)
        }
        _ => service_dispatcher::start(SERVICE, ffi_main).map_err(|e| e.to_string()),
    }
}

define_windows_service!(ffi_main, service_main);

fn service_main(_: Vec<OsString>) {
    let (tx, rx) = mpsc::channel();
    let (sleep, power) = mpsc::channel();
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
            let _ = sleep.send(Power::Suspend);
            let _ = control.send(Message::Save);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::PowerEvent(PowerEventParam::ResumeAutomatic | PowerEventParam::ResumeSuspend) => {
            let _ = sleep.send(Power::Resume);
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
    let result = engine_loop(options(&[]), tx, rx, power);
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

/// Installers and updates run from a new path each time.
const MOST_PROGRAMS: usize = 2_000;
/// Checking a signature reads the whole file, while everything else waits.
const LARGEST_PROGRAM: u64 = 500_000_000;

/// Signature checks are slow, so each file is checked once until it changes.
#[derive(Default)]
struct Publishers(HashMap<(PathBuf, Option<SystemTime>), Option<String>>);

impl Publishers {
    fn of(&mut self, path: &Path) -> Option<String> {
        if self.0.len() >= MOST_PROGRAMS {
            self.0.clear();
        }
        // Never reach out to a network share, or whatever else a path can lead to.
        if !path.to_str().is_some_and(is_local_file_path) {
            return None;
        }
        let file = std::fs::metadata(path).ok()?;
        if file.len() > LARGEST_PROGRAM {
            return None;
        }
        self.0
            .entry((path.to_path_buf(), file.modified().ok()))
            .or_insert_with(|| signer::publisher(path))
            .clone()
    }
}

/// Programs by who made them, with the path of each.
fn activity(drained: Vec<Drained>, publishers: &mut Publishers) -> (Vec<Activity>, HashMap<AppKey, PathBuf>) {
    let mut paths = HashMap::new();
    let activity = drained
        .into_iter()
        .filter_map(|d| {
            let path = PathBuf::from(&*d.program);
            let app = AppKey {
                publisher: publishers.of(&path),
                program: path.file_name()?.to_string_lossy().to_lowercase(),
            };
            paths.insert(app.clone(), path);
            Some(Activity {
                app,
                written: d.written,
                rewritten: d.rewritten,
                places: d.places,
            })
        })
        .collect();
    (activity, paths)
}

/// Take what was written since the last time to the engine.
/// `listed` is where the programs with a listed problem are.
fn tick(
    watch: &Watch,
    engine: &mut Engine,
    publishers: &mut Publishers,
    listed: &mut HashMap<AppKey, PathBuf>,
) {
    let (drained, lost) = watch.drain(engine.since());
    recorder::debug("programs that wrote", drained.len() as u64);
    let hour = trace::hour();
    if lost {
        engine.lost_events(hour);
    }
    let (activity, paths) = activity(drained, publishers);
    let version = |path: &PathBuf| {
        path.to_str().filter(|p| is_local_file_path(p))?;
        signer::version(path)
    };
    // Only signed programs are listed, and only those on a local drive count as signed.
    listed.extend(paths.iter().map(|(app, path)| (app.clone(), path.clone())));
    listed.retain(|app, path| {
        let here = engine.is_listed(app) && path.is_file();
        if here {
            // Looked up every time: a version that solves the problem may write too little to be seen.
            engine.runs(app.clone(), version(path));
        } else {
            engine.is_gone(app);
        }
        here
    });
    let raised = engine.tick(today(), hour, activity, &mut |app| Facts {
        version: paths.get(app).and_then(version),
        drive_total: drive_win::system_drive_written(),
    });
    if raised > 0 {
        println!("{raised} new alerts");
        recorder::debug("alerts raised", raised as u64);
    }
}

fn engine_loop(
    options: Options,
    tx: mpsc::Sender<Message>,
    rx: mpsc::Receiver<Message>,
    power: mpsc::Receiver<Power>,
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
        recorder::fault(Code::History, error_number(&e));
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

    trace::stop_stale();
    let watch = Watch::default();
    let watching = watch.clone();
    thread::spawn(move || recorder::supervise("trace", || watching.run(&power)));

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

    let mut publishers = Publishers::default();
    let mut listed = HashMap::new();
    for message in rx {
        match message {
            Message::Tick => tick(&watch, &mut engine, &mut publishers, &mut listed),
            Message::Request(Request::GetStatus, reply) => {
                let _ = reply.send(Response::Status(Status {
                    version: env!("CARGO_PKG_VERSION").into(),
                    parts: recorder::parts(),
                    errors: recorder::errors(),
                    debug_log: recorder::debug_tail(8000),
                    nearest: engine.nearest(),
                    notices: engine.notices(),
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
                tick(&watch, &mut engine, &mut publishers, &mut listed);
                engine.save();
            }
            Message::Stop => break,
        }
        if let Some((code, number)) = engine.take_fault() {
            recorder::fault(code, number);
        }
        recorder::flush_due();
    }
    tick(&watch, &mut engine, &mut publishers, &mut listed);
    engine.save();
    // Do not leave the trace's session behind.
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
