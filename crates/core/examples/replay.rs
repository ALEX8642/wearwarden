//! Run the rewriting rule over logs from `tools/churn`, to tune its limits.
//! usage: cargo run --example replay -- <churn log>...
use std::collections::HashMap;
use wearwarden_core::{
    meter::Rewritten,
    rules::{is_rewriting, IN_AN_HOUR},
    sample::AppKey,
    window::Window,
};

fn number(text: &str, before: &str) -> Option<u64> {
    text.split(before).next()?.rsplit(' ').next()?.parse().ok()
}

fn main() {
    for path in std::env::args().skip(1) {
        let text = match std::fs::read(&path) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) => {
                eprintln!("{path}: {e}");
                continue;
            }
        };
        let mut window = Window::default();
        let mut before: HashMap<String, u64> = HashMap::new();
        let mut most: HashMap<String, (u64, usize)> = HashMap::new();
        let (mut first, mut now, mut hour) = (0, 0, 0);
        println!("== {path}");
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("== ") {
                now = rest.split(' ').next().and_then(|t| t.parse().ok()).unwrap_or(now);
                first = if first == 0 { now } else { first };
                hour = (now / 3600) as u32;
                window.awake(hour);
                continue;
            }
            let Some((name, rest)) = line.trim_start().split_once(": waste ") else {
                continue;
            };
            let Some(total) = number(rest, "MB of") else {
                continue;
            };
            let seen = before.entry(name.to_string()).or_default();
            let new = total.saturating_sub(*seen);
            *seen = total.max(*seen);
            if new == 0 {
                continue;
            }
            let app = AppKey {
                publisher: None,
                program: name.to_string(),
            };
            let bytes = new << 20;
            let file = Rewritten {
                path: String::new(),
                size: 1,
                bytes,
                hour,
            };
            window.add(&app, &file);
            let hours = window.rewritten(&app);
            let steady = hours.values().filter(|h| **h >= IN_AN_HOUR).count();
            let new_alert = is_rewriting(&hours, hour) && !most.get(name).is_some_and(|m| m.0 == u64::MAX);
            if new_alert {
                println!("  ALERT {name} after {:.1} h", (now - first) as f64 / 3600.0);
                most.insert(name.to_string(), (u64::MAX, steady));
            }
            let m = most.entry(name.to_string()).or_default();
            *m = (m.0.max(hours.values().sum()), m.1.max(steady));
        }
        println!(
            "  {:.1} h in all. Closest without an alert:",
            (now - first) as f64 / 3600.0
        );
        let mut quiet: Vec<_> = most.into_iter().filter(|(_, m)| m.0 != u64::MAX).collect();
        quiet.sort_by_key(|(_, m)| std::cmp::Reverse(*m));
        for (name, (bytes, hours)) in quiet.into_iter().take(4) {
            println!("    {name}: {} MB, {hours} steady hours", bytes / 1_000_000);
        }
    }
}
