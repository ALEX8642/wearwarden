//! Sending bug reports: queued on disk first, so nothing is lost and every one can be read.
use crate::{client, settings, system};
use std::{path::PathBuf, sync::Mutex, time::Duration};
use wearwarden_core::{
    diag::{location, Code},
    outbox::Outbox,
    protocol::{Request, Response, Status},
    recorder,
    report::{self, Fault, Part, Working},
};

/// The relay, fixed when the program is built. Without one, reports are only kept.
const URL: Option<&str> = option_env!("WEARWARDEN_REPORT_URL");

pub fn outbox() -> Outbox {
    Outbox::new(&settings::folder().join("reports"))
}

fn status() -> Option<Status> {
    match client::ask(&Request::GetStatus) {
        Ok(Response::Status(status)) => Some(status),
        _ => None,
    }
}

/// Newest first, each with when it last happened.
fn faults(service: Option<&Status>) -> Vec<(u64, Fault)> {
    let theirs = service.into_iter().flat_map(|s| &s.errors);
    let mut all: Vec<(u64, Fault)> = theirs
        .map(|e| (e.last, Fault::new(Part::Service, e)))
        .chain(
            recorder::errors()
                .iter()
                .map(|e| (e.last, Fault::new(Part::Tray, e))),
        )
        .collect();
    all.sort_by_key(|(last, _)| std::cmp::Reverse(*last));
    all
}

/// How WearWarden is doing. Taken once for a report, so that what is sent is what was shown.
pub struct Health {
    parts: Vec<Working>,
    faults: Vec<Fault>,
    log: Option<String>,
}

impl Health {
    pub fn now() -> Self {
        let service = status();
        let mut parts = service.as_ref().map_or_else(Vec::new, |s| s.parts.clone());
        parts.push(Working {
            name: "service".into(),
            ok: service.is_some(),
        });
        let log: String = [
            service.as_ref().and_then(|s| s.debug_log.clone()),
            recorder::debug_tail(4000),
        ]
        .into_iter()
        .flatten()
        .collect();
        // Why the service does not answer now. An earlier failure can have had another reason.
        let down = service.is_none().then(|| Fault {
            part: Part::Tray,
            code: Code::ServiceUnreachable,
            location: location(file!(), line!()),
            os_error: system::service_state(),
            count: 1,
        });
        let recorded = faults(service.as_ref()).into_iter().map(|(_, f)| f);
        Self {
            parts,
            faults: down.into_iter().chain(recorded).collect(),
            log: (!log.is_empty()).then_some(log),
        }
    }

    /// Exactly the bytes a report with these words would send.
    pub fn report(&self, description: &str) -> Vec<u8> {
        let report = report::manual(
            env!("CARGO_PKG_VERSION"),
            system::windows_build(),
            description,
            self.parts.clone(),
            self.faults.clone(),
            self.log.clone(),
        );
        serde_json::to_vec(&report).unwrap_or_default()
    }
}

/// Exactly the bytes a report about an alert would send.
pub fn alert(program: &str, description: &str, contact: &str, details: &str) -> Vec<u8> {
    let report = report::alert(
        env!("CARGO_PKG_VERSION"),
        system::windows_build(),
        program,
        description,
        contact,
        details,
    );
    serde_json::to_vec(&report).unwrap_or_default()
}

pub fn queue_automatic() {
    let service = status();
    outbox().queue_auto(
        env!("CARGO_PKG_VERSION"),
        system::windows_build(),
        &faults(service.as_ref()),
        recorder::now(),
    );
}

/// Send what is waiting. Returns what the relay refused.
pub fn flush() -> Vec<PathBuf> {
    // The window and the background loop must not send one file twice.
    static SENDING: Mutex<()> = Mutex::new(());
    let _one = SENDING.lock().unwrap_or_else(|e| e.into_inner());
    let out = outbox();
    let mut refused = Vec::new();
    let Some(url) = URL else {
        return refused;
    };
    for path in out.pending() {
        let Ok(body) = std::fs::read(&path) else {
            continue;
        };
        let sent = ureq::post(url)
            .config()
            .timeout_global(Some(Duration::from_secs(15)))
            .build()
            .header("Content-Type", "application/json")
            .header("User-Agent", "wearwarden")
            .send(&body[..]);
        match sent {
            Ok(_) => out.sent(&path),
            // Too many requests is worth another try; other refusals are not.
            Err(ureq::Error::StatusCode(code)) if (400..500).contains(&code) && code != 429 => {
                recorder::fault(Code::Send, Some(code.into()));
                out.rejected(&path);
                refused.push(path);
            }
            Err(_) => {
                recorder::fault(Code::Send, None);
                return refused;
            }
        }
    }
    refused
}
