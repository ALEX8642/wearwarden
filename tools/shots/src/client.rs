use std::{
    io,
    sync::atomic::{AtomicBool, Ordering},
};
use wearwarden_core::{
    engine::Alert,
    index::{Explanation, Index},
    protocol::{Notice, Request, Response, Status},
    report::Working,
    sample::AppKey,
    window::Rewrite,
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
        hours: 14,
    };
    Alert {
        id: 1,
        app: app(if signed { "Example Corporation" } else { "" }, "overlay.exe"),
        today: 6_900_000_000,
        typical: signed.then_some(840_000_000),
        reason: None,
        rewrites: vec![
            file(
                r"C:\Users\alex\AppData\Local\Example\Overlay\telemetry.db",
                5_520_000_000,
                12_400_000,
            ),
            file(
                r"C:\Users\alex\AppData\Local\Example\Overlay\cache\index.json",
                910_000_000,
                2_400_000,
            ),
        ],
        places: vec![],
        version: None,
        drive_total: Some(18_700_000_000_000),
        day: 0,
        rewritten: 6_430_000_000,
        hours: 14,
        rewriting: true,
        days: 0,
        at_least: false,
        known: signed
            .then(|| Explanation {
                publisher: "Example Corporation".into(),
                program: "overlay.exe".into(),
                files: vec!["telemetry.db".into()],
                what: "How often each game is played, saved every second.".into(),
                avoidable: true,
                fix: Some("Turn off \"Usage statistics\" in the overlay's settings.".into()),
                cost: Some("The overlay no longer shows play time.".into()),
                link: "https://github.com/ALEX8642/wearwarden/blob/main/docs/known-heavy-writers.md".into(),
            })
            .into_iter()
            .collect(),
        problem: None,
        a_day: Some(6_900_000_000),
    }
}

pub fn notice(fixed_in: Option<&str>) -> Notice {
    let mut problem = Index::shipped().problems.remove(0);
    problem.fixed_in = fixed_in.map(Into::into);
    Notice {
        problem,
        version: Some("2.4.0.0".into()),
        new: true,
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
            version: "0.6.1".into(),
            parts: ["trace", "pipe"].map(part).to_vec(),
            errors: Vec::new(),
            debug_log: None,
            nearest: None,
            notices: Vec::new(),
        }),
        Request::ShareText(_) => Response::Text(Some(
            "program: overlay.exe\npublisher: Example Corporation\nversion: 4.2\ntypical_day: 1 GB\n\
             busy_day: 50 GB\nlocations: %LOCALAPPDATA%\\Example\\*.db\nrewrite_ratio: 50"
                .into(),
        )),
        Request::GetTop => Response::Top {
            days: 7,
            apps: vec![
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
            ],
        },
        _ => Response::Ok,
    })
}
