//! The words and links the tray shows.
use crate::engine::Alert;
use crate::{diag::Entry, protocol::Status};

const ISSUES: &str = "https://github.com/ALEX8642/wearwarden/issues/new?title=Signature&body=";

pub const SHARE_WARNING: &str = "Submitting on GitHub is public and linked to your account.";

pub fn size(bytes: u64) -> String {
    let (unit, scale) = match bytes {
        1_000_000_000_000.. => ("TB", 1e12),
        1_000_000_000.. => ("GB", 1e9),
        1_000_000.. => ("MB", 1e6),
        1_000.. => ("KB", 1e3),
        _ => ("B", 1.0),
    };
    let text = format!("{:.1}", bytes as f64 / scale);
    format!("{} {unit}", text.strip_suffix(".0").unwrap_or(&text))
}

pub fn alert_sentence(alert: &Alert) -> String {
    let mut text = format!("{} wrote {} today", alert.app.program, size(alert.today));
    if let Some(typical) = alert.typical {
        text += &format!("; it normally writes about {} a day", size(typical));
    }
    if let Some(r) = alert.rewrites.first() {
        text += &format!(
            ", and rewrote a {} file {} times over",
            size(r.size),
            r.written / r.size.max(1)
        );
    }
    text + "."
}

/// A prefilled issue holding exactly `text`, and nothing else about this PC.
pub fn share_url(text: &str) -> String {
    let body: String = text
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    format!("{ISSUES}{body}")
}

/// Fetch at most once a day, and never when turned off.
pub fn should_fetch(enabled: bool, last_day: Option<u32>, today: u32) -> bool {
    enabled && last_day != Some(today)
}

/// What the Status window says.
pub fn status_text(service: Option<&Status>, tray_errors: &[Entry]) -> String {
    let line = |e: &Entry| {
        let os = e.os_error.map_or(String::new(), |n| format!(" (error {n})"));
        format!("\n  {}{os}, {} times", e.code.as_str(), e.count)
    };
    let mut text = match service {
        Some(s) => {
            let mut text = format!("Version {}", s.version);
            for part in &s.parts {
                let state = if part.ok { "working" } else { "not working" };
                text += &format!("\n{}: {state}", part.name);
            }
            text
        }
        None => "service: not reachable".into(),
    };
    let mut errors: Vec<&Entry> = service
        .iter()
        .flat_map(|s| &s.errors)
        .chain(tray_errors)
        .collect();
    errors.sort_by_key(|e| std::cmp::Reverse(e.last));
    if errors.is_empty() {
        return text + "\n\nNo errors recorded.";
    }
    text += "\n\nRecent errors:";
    for e in errors.into_iter().take(8) {
        text += &line(e);
    }
    text
}

/// A report as a person reads it. Every field is shown, including any this does not know.
pub fn preview_text(body: &[u8]) -> String {
    let Ok(serde_json::Value::Object(mut report)) = serde_json::from_slice(body) else {
        return "The report could not be read.".into();
    };
    let text = |v: &serde_json::Value| v.as_str().map_or_else(|| v.to_string(), str::to_string);
    let fault = |e: &serde_json::Value| {
        let os = match &e["os_error"] {
            serde_json::Value::Null => String::new(),
            n => format!(" (error {n})"),
        };
        let (part, code, at) = (text(&e["part"]), text(&e["code"]), text(&e["location"]));
        format!("  {part}: {code} at {at}{os}, {} times", e["count"])
    };
    let mut out = Vec::new();
    let kind = report.remove("kind").map(|k| text(&k));
    for (key, label) in [("version", "App version"), ("windows_build", "Windows build")] {
        if let Some(v) = report.remove(key) {
            out.push(format!("{label}: {}", text(&v)));
        }
    }
    if kind.as_deref() == Some("auto") {
        out.push(fault(&serde_json::Value::Object(report.clone())));
        return out.join("\n");
    }
    if let Some(v) = report.remove("description") {
        let words = text(&v).replace('\r', "").replace('\n', "\n  ");
        out.push(format!("\nWhat you wrote:\n  {words}"));
    }
    if let Some(serde_json::Value::Array(parts)) = report.remove("parts") {
        out.push("\nParts:".into());
        for p in parts {
            let state = if p["ok"] == true { "working" } else { "not working" };
            out.push(format!("  {}: {state}", text(&p["name"])));
        }
    }
    if let Some(serde_json::Value::Array(errors)) = report.remove("errors") {
        out.push("\nRecent errors:".into());
        if errors.is_empty() {
            out.push("  none".into());
        }
        out.extend(errors.iter().map(fault));
    }
    if let Some(v) = report.remove("debug_log").filter(|v| !v.is_null()) {
        out.push(format!("\nDebug log:\n{}", text(&v).trim_end()));
    }
    for (key, v) in report {
        out.push(format!("{key}: {}", text(&v)));
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_reads_as_text_and_leaves_nothing_out() {
        use crate::{diag::Code, report};
        let fault = report::Fault {
            part: report::Part::Tray,
            code: Code::Notify,
            location: "crates/tray/src/app.rs:9".into(),
            os_error: Some(1460),
            count: 7,
        };
        let parts = vec![crate::report::Working {
            name: "pipe".into(),
            ok: false,
        }];
        let log = Some("1700000000 inspecting 1\n".to_string());
        let manual = report::manual("0.1.2", 26300, "it broke\nbadly", parts, vec![fault.clone()], log);
        let text = preview_text(&serde_json::to_vec(&manual).unwrap());
        for expected in [
            "App version: 0.1.2",
            "Windows build: 26300",
            "it broke\n  badly",
            "pipe: not working",
            "tray: notify at crates/tray/src/app.rs:9 (error 1460), 7 times",
            "1700000000 inspecting 1",
        ] {
            assert!(text.contains(expected), "{expected} missing from {text}");
        }
        assert!(!text.contains('{') && !text.contains('"'));
        let auto = report::auto("0.1.2", 26300, fault);
        assert!(preview_text(&serde_json::to_vec(&auto).unwrap()).contains("tray: notify"));
    }

    #[test]
    fn the_status_text_says_what_is_broken() {
        use crate::{diag::Code, report::Working};
        let status = crate::protocol::Status {
            version: "0.1.0".into(),
            parts: vec![
                Working {
                    name: "pipe".into(),
                    ok: true,
                },
                Working {
                    name: "trace".into(),
                    ok: false,
                },
            ],
            errors: vec![crate::diag::Entry {
                code: Code::Trace,
                location: "x:1".into(),
                os_error: Some(5),
                count: 3,
                first: 0,
                last: 100,
            }],
            debug_log: None,
        };
        let text = status_text(Some(&status), &[]);
        assert!(text.contains("trace: not working"));
        assert!(text.contains("trace (error 5), 3 times"));
        assert!(status_text(None, &[]).contains("service: not reachable"));
    }
    use crate::{engine::Alert, rewrite::Rewrite, rules::Reason, sample::AppKey};

    fn alert(rewrites: Vec<Rewrite>) -> Alert {
        Alert {
            id: 1,
            app: AppKey {
                publisher: Some("Acme".into()),
                program: "a.exe".into(),
            },
            today: 31_000_000_000,
            typical: Some(200_000_000),
            reason: Some(Reason::AboveOwnNormal),
            rewrites,
            drive_total: None,
            day: 0,
        }
    }
    fn rewrite() -> Rewrite {
        Rewrite {
            path: r"C:\x.json".into(),
            written: 30_000_000_000,
            size: 40_000_000,
        }
    }

    #[test]
    fn alert_text_is_one_sentence() {
        let text = alert_sentence(&alert(vec![]));
        assert_eq!(
            text,
            "a.exe wrote 31 GB today; it normally writes about 200 MB a day."
        );
    }
    #[test]
    fn alert_mentions_rewriting_and_never_claims_ssd_writes() {
        let text = alert_sentence(&alert(vec![rewrite()]));
        assert!(text.contains("rewrote a 40 MB file 750 times over"), "{text}");
        assert!(!text.contains("SSD"));
        assert_eq!(text.matches(". ").count(), 0);
    }
    #[test]
    fn share_url_contains_only_the_shown_text() {
        let url = share_url("a b&c=\"d\"\n");
        assert_eq!(
            url,
            "https://github.com/ALEX8642/wearwarden/issues/new?title=Signature&body=a%20b%26c%3D%22d%22%0A"
        );
    }
    #[test]
    fn download_off_makes_no_request() {
        assert!(!should_fetch(false, None, 10));
        assert!(should_fetch(true, None, 10));
        assert!(!should_fetch(true, Some(10), 10));
        assert!(should_fetch(true, Some(9), 10));
    }
    #[test]
    fn sizes_read_naturally() {
        assert_eq!(
            (size(999), size(1_500_000), size(2_000_000_000)),
            ("999 B".into(), "1.5 MB".into(), "2 GB".into())
        );
    }
    #[test]
    fn large_totals_are_in_terabytes() {
        assert_eq!(size(7_300_000_000_000), "7.3 TB");
    }
}
