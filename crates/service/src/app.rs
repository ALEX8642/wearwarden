//! Wires the engine to Windows: one thread owns the engine and hears from a timer, the pipe,
//! the tracer and the service manager.
use crate::{config, defaults, pipe, sample_win, signer, trace};
use std::{
    collections::HashMap,
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{mpsc, OnceLock},
    thread,
    time::{Duration, SystemTime},
};
use wearwarden_core::{
    day::day_number,
    engine::{Engine, Inspect},
    protocol::{Request, Response},
    rewrite::FileEvent,
    sample::AppKey,
    store::Store,
    update::verify_update,
};
use windows_service::{
    define_windows_service,
    service::*,
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
};
use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};

const SERVICE: &str = "WearWarden";

pub enum Message {
    Tick,
    Request(Request, mpsc::Sender<Response>),
    Inspected(AppKey, Vec<FileEvent>),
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
        // Sleep, hibernate and the like: keep what is in memory.
        ServiceControl::PowerEvent(_) => {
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
    std::fs::create_dir_all(&options.data).map_err(|e| e.to_string())?;
    let config = config::load(&options.data);
    let store = Store::open(&options.data.join("history.db")).map_err(|e| e.to_string())?;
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
        for job in queue {
            let events = trace::inspect(&job.pids, limit).unwrap_or_else(|e| {
                eprintln!("trace failed: {e}");
                Vec::new()
            });
            if results.send(Message::Inspected(job.app, events)).is_err() {
                break;
            }
        }
    });

    let requests = tx.clone();
    let sid = options.user_sid.unwrap_or(config.user_sid);
    thread::spawn(move || {
        let served = pipe::serve(pipe::NAME, &sid, |request| {
            let (reply, answer) = mpsc::channel();
            if requests.send(Message::Request(request, reply)).is_err() {
                return Response::Error("stopping".into());
            }
            answer
                .recv()
                .unwrap_or_else(|_| Response::Error("stopping".into()))
        });
        if let Err(e) = served {
            eprintln!("pipe failed: {e}");
        }
    });

    let mut publishers = Publishers::default();
    for message in rx {
        match message {
            Message::Tick => {
                let samples: Vec<_> = sample_win::sample(&mut |p| publishers.of(p))
                    .into_iter()
                    .map(|(s, _)| s)
                    .collect();
                for job in engine.tick(today(), &samples) {
                    println!("inspecting {}", job.app.program);
                    let _ = jobs.send(job);
                }
            }
            Message::Inspected(app, events) => engine.inspected(&app, events),
            Message::Request(
                Request::Update {
                    package,
                    signature,
                    version,
                },
                reply,
            ) => {
                let done = if config.silent_updates {
                    install(&options.data, Path::new(&package), &signature, &version)
                } else {
                    Err("silent updates are off".into())
                };
                let _ = reply.send(done.map_or_else(Response::Error, |()| Response::Ok));
            }
            Message::Request(request, reply) => {
                let _ = reply.send(engine.handle(request, today()));
            }
            Message::Save => engine.save(),
            Message::Stop => break,
        }
    }
    engine.save();
    // A trace may be mid-way; do not leave its session behind.
    trace::stop_stale();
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

/// Verify a private copy, then run that copy: the original could be swapped after checking.
fn install(data: &Path, package: &Path, signature: &[u8], version: &str) -> Result<(), String> {
    const LARGEST: u64 = 100_000_000;
    let key = release_key().ok_or("this build has no release key")?;
    if std::fs::metadata(package).map_err(|e| e.to_string())?.len() > LARGEST {
        return Err("package too large".into());
    }
    let bytes = std::fs::read(package).map_err(|e| e.to_string())?;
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
