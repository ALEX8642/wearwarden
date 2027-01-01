//! Sending bug reports: queued on disk first, so nothing is lost and every one can be read.
use crate::{client, settings, system};
use std::{path::PathBuf, sync::Mutex, time::Duration};
use wearwarden_core::{
    diag::{Code, Entry},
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

/// Exactly the bytes a manual report would send.
pub fn manual(description: &str) -> Vec<u8> {
    let service = status();
    let known = |e: &Entry| e.code == Code::ServiceUnreachable;
    // Once only: what is sent has to be what was shown.
    if service.is_none() && !recorder::errors().iter().any(known) {
        recorder::fault(Code::ServiceUnreachable, system::service_state());
    }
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
    let report = report::manual(
        env!("CARGO_PKG_VERSION"),
        system::windows_build(),
        description,
        parts,
        faults(service.as_ref()).into_iter().map(|(_, f)| f).collect(),
        (!log.is_empty()).then_some(log),
    );
    serde_json::to_vec(&report).unwrap_or_default()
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
