use std::{
    io,
    sync::atomic::{AtomicBool, Ordering},
};
use wearwarden_core::{
    engine::Alert,
    protocol::{Request, Response, Status},
    report::Working,
    rewrite::Rewrite,
    rules::Reason,
    sample::AppKey,
};

pub static DOWN: AtomicBool = AtomicBool::new(false);

fn app(publisher: &str, program: &str) -> AppKey {
    AppKey {
        publisher: (!publisher.is_empty()).then(|| publisher.into()),
        program: program.into(),
    }
}

pub fn alert(signed: bool) -> Alert {
    let file = |path: &str, written, size| Rewrite {
        path: path.into(),
        written,
        size,
    };
    Alert {
        id: 1,
        app: app(if signed { "Example Corporation" } else { "" }, "overlay.exe"),
        today: 61_400_000_000,
        typical: signed.then_some(840_000_000),
        reason: Some(Reason::DailyCap),
        rewrites: vec![
            file(
                r"C:\Users\alex\AppData\Local\Example\Overlay\telemetry.db",
                941_654_016,
                12_423_168,
            ),
            file(
                r"C:\Users\alex\AppData\Local\Example\Overlay\cache\index.json",
                201_449_472,
                2_379_776,
            ),
        ],
        drive_total: Some(18_700_000_000_000),
        day: 0,
    }
}

pub fn ask(request: &Request) -> io::Result<Response> {
    if DOWN.load(Ordering::Relaxed) {
        return Err(io::ErrorKind::NotFound.into());
    }
    let part = |name: &str| Working {
        name: name.into(),
        ok: true,
    };
    Ok(match request {
        Request::GetAlerts => Response::Alerts(vec![alert(true)]),
        Request::GetStatus => Response::Status(Status {
            version: "0.1.0".into(),
            parts: ["sampling", "trace", "pipe"].map(part).to_vec(),
            errors: Vec::new(),
            debug_log: None,
        }),
        Request::ShareText(_) => Response::Text(Some(
            "program: overlay.exe\npublisher: Example Corporation\nversion: 4.2\ntypical_day: 1 GB\n\
             busy_day: 50 GB\nlocations: %LOCALAPPDATA%\\Example\\*.db\nrewrite_ratio: 50"
                .into(),
        )),
        Request::GetTop => Response::Top(vec![
            (app("Valve Corp.", "steam.exe"), 105_215_459_293),
            (app("Anthropic, PBC", "claude.exe"), 4_777_870_824),
            (app("Valve Corp.", "steamwebhelper.exe"), 2_626_576_268),
            (app("Microsoft Windows Publisher", "svchost.exe"), 1_755_247_702),
            (app("Intel Corporation", "esrv_svc.exe"), 1_657_324_088),
            (app("Google LLC", "chrome.exe"), 954_099_516),
            (app("Microsoft Windows", "tiworker.exe"), 650_256_615),
            (app("Microsoft Windows", "msmpeng.exe"), 611_600_641),
            (app("", "some-long-unsigned-program-name-tool.exe"), 280_000_000),
            (app("Microsoft Corporation", "msedge.exe"), 201_332_543),
            (app("DEVOLUTIONS INC.", "unigetui.exe"), 84_823_968),
        ]),
        _ => Response::Ok,
    })
}
