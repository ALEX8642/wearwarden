//! Exactly what a bug report holds. The relay rejects anything else.
use crate::diag::{Code, Entry};
use serde::Serialize;

/// The most the relay accepts.
pub const LIMIT: usize = 16_000;
/// Characters the relay takes of each text.
pub const DESCRIPTION: usize = 2000;
pub const CONTACT: usize = 200;
const PROGRAM: usize = 100;
const DETAILS: usize = 8000;
/// An alert can be longer: file names in some languages take three bytes a letter.
const ALERT_LIMIT: usize = 39_000;
const LEFT_OUT: &str = "\n(the rest is left out)";
const FAULTS: usize = 20;
const WEEK: u64 = 7 * 86_400;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Part {
    Service,
    Tray,
}

#[derive(Debug, Clone, Serialize)]
pub struct Fault {
    pub part: Part,
    pub code: Code,
    pub location: String,
    pub os_error: Option<i32>,
    pub count: u32,
}

impl Fault {
    pub fn new(part: Part, entry: &Entry) -> Self {
        Self {
            part,
            code: entry.code,
            location: entry.location.clone(),
            os_error: entry.os_error,
            count: entry.count,
        }
    }
}

/// Whether one of the app's parts is working.
#[derive(Debug, Clone, PartialEq, Serialize, serde::Deserialize)]
pub struct Working {
    pub name: String,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Report {
    Auto {
        version: String,
        windows_build: u32,
        #[serde(flatten)]
        fault: Fault,
    },
    Manual {
        version: String,
        windows_build: u32,
        description: String,
        parts: Vec<Working>,
        errors: Vec<Fault>,
        debug_log: Option<String>,
    },
    /// An alert about some other program.
    Alert {
        version: String,
        windows_build: u32,
        program: String,
        description: String,
        /// Only if the user wants an answer.
        contact: String,
        details: String,
    },
}

/// As much of the details as a report holds. The user is shown this, so it does not depend on what
/// they type.
pub fn fit_details(details: &str) -> String {
    if details.chars().count() <= DETAILS {
        return details.into();
    }
    let kept: String = details.chars().take(DETAILS - LEFT_OUT.len()).collect();
    kept + LEFT_OUT
}

/// An alert the user chose to send, cut to what the relay accepts.
pub fn alert(
    version: &str,
    windows_build: u32,
    program: &str,
    description: &str,
    contact: &str,
    details: &str,
) -> Report {
    let cut = |text: &str, most: usize| -> String { text.chars().take(most).collect() };
    let mut most = DETAILS;
    loop {
        let report = Report::Alert {
            version: version.to_string(),
            windows_build,
            program: cut(program, PROGRAM),
            description: cut(description, DESCRIPTION),
            contact: cut(contact, CONTACT),
            details: cut(details, most),
        };
        // Only text no file name or keyboard can hold is ever too long here.
        if most == 0 || serde_json::to_vec(&report).map_or(0, |b| b.len()) <= ALERT_LIMIT {
            return report;
        }
        most /= 2;
    }
}

pub fn auto(version: &str, windows_build: u32, fault: Fault) -> Report {
    Report::Auto {
        version: version.to_string(),
        windows_build,
        fault,
    }
}

/// The user's words plus what helps to read them, cut to what the relay accepts.
pub fn manual(
    version: &str,
    windows_build: u32,
    description: &str,
    parts: Vec<Working>,
    mut faults: Vec<Fault>,
    debug_log: Option<String>,
) -> Report {
    faults.truncate(FAULTS);
    let mut description: String = description.chars().take(DESCRIPTION).collect();
    let mut log = debug_log;
    loop {
        let report = Report::Manual {
            version: version.to_string(),
            windows_build,
            description: description.clone(),
            parts: parts.clone(),
            errors: faults.clone(),
            debug_log: log.clone(),
        };
        if serde_json::to_vec(&report).map_or(0, |b| b.len()) <= LIMIT {
            return report;
        }
        // Give up the oldest debug lines first, then errors, then the user's words.
        if let Some(text) = log.take() {
            // Cut after a line end: the relay refuses half a line.
            let half = text.len() / 2;
            let end = text.as_bytes()[half..].iter().position(|b| *b == b'\n');
            log = end
                .map(|at| text[half + at + 1..].to_string())
                .filter(|t| !t.is_empty());
        } else if faults.len() > 1 {
            faults.truncate(faults.len() / 2);
        } else {
            let keep = description.chars().count() / 2;
            description = description.chars().take(keep).collect();
        }
    }
}

/// What makes two automatic reports the same one.
pub fn key(version: &str, fault: &Fault) -> String {
    format!(
        "{version} {:?} {} {} {:?}",
        fault.part,
        fault.code.as_str(),
        fault.location,
        fault.os_error
    )
}

pub fn due(sent: &[(String, u64)], version: &str, fault: &Fault, now: u64) -> bool {
    let key = key(version, fault);
    !sent
        .iter()
        .any(|(k, at)| *k == key && now < at.saturating_add(WEEK))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> Entry {
        Entry {
            code: Code::Trace,
            location: "crates/service/src/app.rs:7".into(),
            os_error: Some(5),
            count: 2,
            first: 1,
            last: 9,
            version: String::new(),
        }
    }

    fn json<T: Serialize>(t: &T) -> serde_json::Value {
        serde_json::to_value(t).unwrap()
    }

    fn keys(v: &serde_json::Value) -> Vec<&str> {
        v.as_object().unwrap().keys().map(String::as_str).collect()
    }

    #[test]
    fn an_automatic_report_holds_only_fixed_fields() {
        let r = json(&auto("0.1.0", 26300, Fault::new(Part::Service, &entry())));
        assert_eq!(
            keys(&r),
            [
                "code",
                "count",
                "kind",
                "location",
                "os_error",
                "part",
                "version",
                "windows_build"
            ]
        );
        assert_eq!(
            (r["kind"].as_str(), r["code"].as_str(), r["part"].as_str()),
            (Some("auto"), Some("trace"), Some("service"))
        );
    }

    #[test]
    fn every_code_is_sent_as_its_stable_name() {
        for code in Code::ALL {
            assert_eq!(json(&code), code.as_str());
        }
    }

    #[test]
    fn a_long_report_is_cut_to_fit_the_relay() {
        let text = "é\u{1}".repeat(5000);
        let log = "1 tick 1\n".repeat(5000);
        let faults = vec![Fault::new(Part::Tray, &entry()); 500];
        let report = manual("0.1.0", 26300, &text, vec![], faults, Some(log));
        assert!(serde_json::to_vec(&report).unwrap().len() <= LIMIT);
        let r = json(&report);
        assert_eq!(r["kind"], "manual");
        assert!(r["description"].as_str().unwrap().chars().count() <= 2000);
        assert!(!r["errors"].as_array().unwrap().is_empty());
    }

    #[test]
    fn an_alert_is_cut_to_fit_the_relay() {
        for text in ["é", "\u{1}", "x", "\u{1f600}"] {
            let long = text.repeat(9000);
            let report = alert("0.1.0", 26300, &long, &long, &long, &long);
            assert!(
                serde_json::to_vec(&report).unwrap().len() <= ALERT_LIMIT,
                "{text:?}"
            );
            let r = json(&report);
            assert_eq!(r["kind"], "alert");
            assert_eq!(r["contact"].as_str().unwrap().chars().count(), 200);
        }
    }

    #[test]
    fn the_details_shown_are_the_details_sent() {
        for letter in ["\u{6f22}", "\\", "\u{1f600}"] {
            let shown = fit_details(&letter.repeat(9000));
            assert!(shown.ends_with(LEFT_OUT) && shown.chars().count() == DETAILS);
            // An edit box counts an emoji as two.
            let note = "\u{6f22}".repeat(DESCRIPTION);
            let r = json(&alert("0.1.0", 1, "a.exe", &note, &note, &shown));
            assert_eq!(r["details"], shown.as_str(), "{letter}");
        }
        assert_eq!(fit_details("short"), "short");
    }

    #[test]
    fn a_cut_debug_log_keeps_whole_lines() {
        for extra in 0..40 {
            let log = format!(
                "{}{}",
                "x".repeat(extra),
                "\n1700000000 processes sampled 312".repeat(900)
            );
            let r = json(&manual("0.1.0", 1, "", vec![], vec![], Some(log)));
            let kept = r["debug_log"].as_str().unwrap();
            assert!(
                kept.lines().all(|l| l == "1700000000 processes sampled 312"),
                "{extra}"
            );
        }
    }

    #[test]
    fn one_report_per_error_per_version_per_week() {
        let fault = Fault::new(Part::Service, &entry());
        let sent = vec![(key("0.1.0", &fault), 1_000_000)];
        assert!(!due(&sent, "0.1.0", &fault, 1_000_000 + 86_400));
        assert!(due(&sent, "0.1.0", &fault, 1_000_000 + 7 * 86_400));
        assert!(due(&sent, "0.1.1", &fault, 1_000_001));
        // A clock set back must not send everything again.
        assert!(!due(&sent, "0.1.0", &fault, 5));
    }
}
