//! The words and links the tray shows.
use crate::engine::Alert;
use crate::{
    diag::Entry,
    paths::known_folders,
    places::Place,
    protocol::{Notice, Status},
    rules::{REALERT_MULTIPLE, REWRITING_HOURS, REWRITING_TOTAL},
    wear::{share_a_year, wear, Wear},
};

const ISSUES: &str = "https://github.com/ALEX8642/wearwarden/issues/new?title=";

/// What only the user can tell. Kept short, as it is part of the link.
const QUESTIONS: &str = "What is this program, and what were you doing when it wrote this much?


\
                         Does it happen often, or was it once, such as an update?


";

pub const SHARE_WARNING: &str =
    "Please answer the questions at the top on GitHub, then submit it there. It is \
                                 public and linked to your account, and you can change the text first.

\
                                 Opening GitHub also snoozes this alert for a week.";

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

/// A size that may be too low says so.
fn amount(alert: &Alert, bytes: u64) -> String {
    let least = if alert.at_least { "at least " } else { "" };
    format!("{least}{}", size(bytes))
}

/// Whether how much it wrote is news, and not only that it was the same files.
pub fn is_about_volume(alert: &Alert) -> bool {
    alert.reason.is_some() || !alert.rewriting
}

pub fn alert_sentence(alert: &Alert) -> String {
    let program = &alert.app.program;
    if !is_about_volume(alert) && alert.days > 0 {
        // The burst has only begun, so it is too early to say how much it matters.
        return format!(
            "{program} saves the same files again and again on most days. Details: tray icon, Alerts."
        );
    }
    if !is_about_volume(alert) {
        let rewritten = amount(alert, alert.rewritten);
        return format!(
            "{program} keeps saving the same files again and again: {rewritten} in the last 24 hours this PC was on."
        );
    }
    let mut text = format!("{program} wrote {} in a day", amount(alert, alert.today));
    if let Some(typical) = alert.typical {
        text += &format!("; it normally writes about {}", size(typical));
    }
    if let Some(r) = alert.rewrites.first() {
        text += &format!(
            ", and rewrote the same {} {} times over",
            size(r.size),
            r.written / r.size.max(1)
        );
    }
    text + "."
}

/// Whether the drive is at risk, and whether the writing is worth reporting anyway.
fn verdict(alert: &Alert, a_day: u64) -> String {
    // A single big day may be a download, and a burst a day may be work the program has to do, so only
    // steady rewriting is called something to fix.
    let start = match (wear(a_day), alert.rewriting && alert.days == 0) {
        (Wear::Fine, _) => "Not a worry for your SSD",
        (Wear::WorthFixing, true) => "Worth fixing when you can",
        (Wear::Urgent, true) => "Fix this soon",
        (Wear::WorthFixing, false) if alert.days > 0 => "Worth a look",
        (Wear::Urgent, false) if alert.days > 0 => "Look into this soon",
        (Wear::WorthFixing, false) => "Worth a look if it happens often",
        (Wear::Urgent, false) => "Look into this soon if it goes on",
    };
    let mut text = format!(
        "{start}: {} every day would use about {} of a typical 1 TB drive's rated life in a year. \
         Smaller drives wear faster.",
        amount(alert, a_day),
        share_a_year(a_day)
    );
    let made_this_way = !alert.known.is_empty() && alert.known.iter().all(|k| !k.avoidable);
    if alert.rewriting && alert.days == 0 && wear(a_day) == Wear::Fine && !made_this_way {
        text += "\nIt is still wasted, so it is worth reporting to whoever makes the program.";
    }
    text + "\n"
}

/// The file that got most of what went to a folder, if one did.
fn mostly(place: &Place, file: &str) -> String {
    if place.file_written > place.written / 2 {
        format!(", mostly {file}")
    } else {
        String::new()
    }
}

/// What to do about rewriting when no way to stop it is known.
fn advice(alert: &Alert) -> &'static str {
    match alert.a_day.map(wear) {
        _ if alert.days == 0 => "\nIf you can do without the program, closing or removing it stops this.",
        Some(Wear::Fine) => {
            "\nYou don't need to do anything. If you know why it does this, choose \"This is expected\"."
        }
        _ => {
            "\nIf you know why it does this, choose \"This is expected\". If not, look for a setting for how often it \
             saves, or ask whoever makes it. If you don't need the program, closing or removing it stops this."
        }
    }
}

/// An alert as its window lays it out.
#[derive(Debug, PartialEq)]
pub struct AlertText {
    pub heading: String,
    pub body: String,
    /// The full paths behind the names in `body`, or nothing.
    pub paths: String,
}

pub fn alert_text(alert: &Alert) -> AlertText {
    const LISTED: usize = 5;
    let program = &alert.app.program;
    let mut body = Vec::new();
    let volume = is_about_volume(alert);
    let heading = if volume {
        format!("{program} wrote {} in a day", amount(alert, alert.today))
    } else if alert.days > 0 {
        format!("{program} saves the same files again and again on most days")
    } else {
        format!("{program} keeps saving the same files again and again")
    };
    if let Some(a_day) = alert.a_day {
        body.push(verdict(alert, a_day));
    }
    if alert.days > 0 {
        let mut days = format!(
            "It saved the same files again and again on {} of the 7 days up to this alert.",
            alert.days
        );
        if alert.known.is_empty() {
            days += " WearWarden cannot see why. It may be work the program has to do.";
        }
        body.push(days);
    }
    if let Some(typical) = alert.typical.filter(|_| volume) {
        body.push(format!("It normally writes about {} a day.", size(typical)));
    }
    body.push(match &alert.app.publisher {
        Some(publisher) => format!("Publisher: {publisher}"),
        None => "Not signed, so its publisher is unknown.".into(),
    });
    if alert.hours > 0 && !alert.rewrites.is_empty() {
        let rewritten = amount(alert, alert.rewritten);
        let span = if alert.days > 0 {
            " (which can be more than one day)"
        } else {
            ""
        };
        body.push(format!(
            "\nIn the last 24 hours this PC was on{span}, it wrote {rewritten} over what was already there:"
        ));
    }
    for r in alert.rewrites.iter().take(LISTED) {
        let name = r.path.rsplit('\\').next().unwrap_or(&r.path);
        body.push(format!(
            "  \u{2022}  {name}: {} into the same {}",
            amount(alert, r.written),
            size(r.size)
        ));
    }
    if let Some(more @ 1..) = alert.rewrites.len().checked_sub(LISTED) {
        body.push(format!("  \u{2022}  and {more} more"));
    }
    if !alert.places.is_empty() {
        body.push("\nWhere most of it went:".into());
    }
    for p in &alert.places {
        let mostly = mostly(p, &p.file);
        body.push(format!("  \u{2022}  {}: {}{mostly}", p.folder, size(p.written)));
    }
    for known in &alert.known {
        let why = if known.avoidable {
            "Most of this writing looks avoidable."
        } else {
            "The program is made this way."
        };
        body.push(format!("\n{}: {} {why}", known.files.join(", "), known.what));
        if let Some(fix) = &known.fix {
            body.push(format!("What you can do: {fix}"));
        }
        if let Some(cost) = &known.cost {
            body.push(format!("What that costs: {cost}"));
        }
    }
    let mut help = alert.known.iter().any(|k| k.fix.is_some());
    if let Some(problem) = &alert.problem {
        // What is known about the files says it better.
        if alert.known.is_empty() {
            body.push(format!(
                "\nThis is a known problem of {}. {}",
                problem.name, problem.what
            ));
        }
        if let Some(version) = &problem.fixed_in {
            body.push(format!(
                "\nA known problem of this program is solved in version {version}. Update it to get the fix."
            ));
            help = true;
        } else if let Some(fix) = problem.fix.as_ref().filter(|_| !help) {
            body.push(format!("What you can do: {fix}"));
            help = true;
        }
    }
    if alert.rewriting && !help {
        body.push(advice(alert).into());
    }
    let paths: Vec<&str> = alert.rewrites.iter().map(|r| r.path.as_str()).collect();
    AlertText {
        heading,
        body: body.join("\n"),
        paths: paths.join("\n"),
    }
}

pub fn notice_sentence(notice: &Notice) -> String {
    let name = &notice.problem.name;
    match &notice.problem.fixed_in {
        Some(version) => format!(
            "{name} writes more than it needs to, and version {version} solves it. Details: tray icon, Alerts."
        ),
        None => format!("{name} is known to write more than it needs to. Details: tray icon, Alerts."),
    }
}

/// The heading and text of the window about a known problem.
pub fn notice_text(notice: &Notice) -> (String, String) {
    let p = &notice.problem;
    let mut text = vec![p.what.clone()];
    if let Some(fixed) = &p.fixed_in {
        let yours = notice.version.as_ref().map_or(String::new(), |v| {
            format!(" {} on this PC is version {v}.", p.program)
        });
        text.push(format!(
            "Solved in version {fixed}.{yours} Update it to get the fix."
        ));
        return (
            format!("An update solves a problem of {}", p.name),
            text.join("\n\n"),
        );
    }
    text.push(format!(
        "This was seen in version {}. It can be less on your PC, and WearWarden raises an alert if it is a lot.",
        p.measured
    ));
    if let Some(fix) = &p.fix {
        text.push(format!("What you can do: {fix}"));
    }
    text.push("You will hear about it once more if a version that solves it comes out.".into());
    let heading = format!("{} is known to write more than it needs to", p.name);
    (heading, text.join("\n\n"))
}

/// Windows may cut off a longer one.
const LONGEST_LINK: usize = 2_000;

/// `text` from the service, what it was seen with, and why there is an alert.
fn share_facts(text: &str, seen_with: &str, alert: &Alert) -> String {
    let mut facts = format!("{text}\n\n{seen_with}\nAlert: {}", share_title(alert));
    if alert.rewritten > 0 {
        facts += &format!(
            "\nRewritten in 24 hours of use: {}, in {} of those hours",
            size(alert.rewritten),
            alert.hours
        );
    }
    if alert.days > 0 {
        facts += &format!("\nDays with a lot of rewriting: {} of 7", alert.days);
    }
    if alert.at_least {
        facts += "\nSome writes were missed, so the amounts are minimums.";
    }
    facts
}

/// The files and folders of an alert: without them nobody can tell what a program was writing. The
/// user's folder goes by its general name.
fn share_files(alert: &Alert, home: &str) -> Vec<String> {
    let files = alert.rewrites.iter().map(|r| {
        format!(
            "{}: {} into the same {}",
            short_path(&r.path, home),
            size(r.written),
            size(r.size)
        )
    });
    let folders = alert.places.iter().map(|p| {
        let folder = short_path(&p.folder, home);
        // The file can be further down, in a folder with the user's name.
        let file = short_path(&format!("{}{}", p.folder, p.file), home);
        let mostly = mostly(p, file.strip_prefix(&folder).unwrap_or(&file));
        format!("{folder}: {}{mostly}", size(p.written))
    });
    files.chain(folders).collect()
}

const FILES: &str = "\n\nFiles and folders:\n";

/// All that a report sent from the app says about an alert, besides what the user types.
pub fn share_details(text: &str, seen_with: &str, alert: &Alert, home: &str) -> String {
    let files = share_files(alert, home);
    let start = if files.is_empty() { "" } else { FILES };
    format!(
        "{}{start}{}",
        share_facts(text, seen_with, alert),
        files.join("\n")
    )
}

/// The same for GitHub, as far as it fits in a link, after questions to answer there.
pub fn share_body(text: &str, seen_with: &str, alert: &Alert, home: &str) -> String {
    let title = share_title(alert);
    let mut body = format!("{QUESTIONS}{}", share_facts(text, seen_with, alert));
    // Unusually long names, which leave no room for more.
    while share_url(&title, &body).len() > LONGEST_LINK - 60 && body.pop().is_some() {}
    let mut left_out = 0;
    let more = |n: usize| format!("\nand {n} more");
    for (n, line) in share_files(alert, home).into_iter().enumerate() {
        let start = if n == left_out { FILES } else { "\n" };
        // Always leaves room to say how many are missing.
        if share_url(&title, &format!("{body}{start}{line}{}", more(usize::MAX))).len() <= LONGEST_LINK {
            body += &format!("{start}{line}");
        } else {
            left_out += 1;
        }
    }
    if left_out > 0 {
        body += &more(left_out);
    }
    body
}

/// The path with `%LOCALAPPDATA%` and the like in place of folders that hold a user name.
fn short_path(path: &str, home: &str) -> String {
    let start = |folder: &str| {
        path.get(..folder.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(folder))
    };
    // The user's folder can be somewhere else than in Users.
    let known = known_folders(path)
        .into_iter()
        .chain((!home.is_empty()).then(|| (home.trim_end_matches('\\').to_string(), "%USERPROFILE%")))
        .filter(|(folder, _)| start(folder) && path[folder.len()..].starts_with('\\'))
        .max_by_key(|(folder, _)| folder.len());
    match known {
        Some((folder, token)) => format!("{token}{}", &path[folder.len()..]),
        None => path.into(),
    }
}

/// What a shared alert is called on GitHub.
pub fn share_title(alert: &Alert) -> String {
    // Room for the rest in the link, whatever the program is called.
    alert_text(alert).heading.chars().take(100).collect()
}

/// A prefilled issue holding exactly `title` and `text`, and nothing else about this PC.
pub fn share_url(title: &str, text: &str) -> String {
    let encode = |s: &str| -> String {
        s.bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    (b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect()
    };
    format!("{ISSUES}{}&body={}", encode(title), encode(text))
}

/// What "This is expected" does, and from when it is heard again.
pub fn expected_text(alert: &Alert) -> String {
    if is_about_volume(alert) {
        let limit = size(alert.today.saturating_mul(REALERT_MULTIPLE));
        return format!("This is expected\nStay quiet unless it writes more than about {limit} in a day");
    }
    // Each file has a limit of its own.
    let more = match &alert.rewrites[..] {
        [file] => {
            let an_hour = file.written / u64::from(file.hours.max(1));
            format!(
                "this one gets more than about {} an hour",
                size(an_hour.saturating_mul(REALERT_MULTIPLE))
            )
        }
        _ => "one of these gets three times what it says above".into(),
    };
    format!("This is expected\nStay quiet unless it is other files, or {more}")
}

/// Fetch at most once a day, and never when turned off.
pub fn should_fetch(enabled: bool, last_day: Option<u32>, today: u32) -> bool {
    enabled && last_day != Some(today)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayState {
    Watching,
    /// An alert waits for an answer.
    Alert,
    NotWatching,
}

/// The tray icon's state, and the words shown when pointing at it.
pub fn tray_state(service: Option<&Status>, alerts: usize) -> (TrayState, String) {
    let Some(status) = service.filter(|s| s.parts.iter().all(|p| p.ok)) else {
        let text = "WearWarden: not watching. Choose Status to see why.";
        return (TrayState::NotWatching, text.into());
    };
    if alerts > 0 {
        let waiting = if alerts == 1 { "alert is" } else { "alerts are" };
        let text = format!("WearWarden: {alerts} {waiting} waiting for an answer");
        return (TrayState::Alert, text);
    }
    let mut text = "WearWarden: watching".to_string();
    if let Some(n) = &status.nearest {
        // Windows shows 127 characters at most, and some take two.
        let name: String = n.program.chars().take(24).collect();
        let total = size(REWRITING_TOTAL);
        let so_far = size(n.rewritten);
        let so_far = so_far.strip_suffix(" GB").unwrap_or(&so_far);
        text += &format!(
            "\nClosest to an alert: {name}, {so_far} of {total}, {} of {REWRITING_HOURS} hours",
            n.hours
        );
    }
    (TrayState::Watching, text)
}

/// The Status window: its heading, its text, and whether all is well.
pub fn status_text(service: Option<&Status>, tray_errors: &[Entry]) -> (String, String, bool) {
    let what = |name: &str| match name {
        "trace" => "Watching what programs write".to_string(),
        "pipe" => "Answering this app".to_string(),
        other => other.to_string(),
    };
    let well = service.is_some_and(|s| s.parts.iter().all(|p| p.ok));
    let heading = match service {
        Some(_) if well => "Everything is working",
        Some(_) => "Something is not working",
        None => "The WearWarden service is not answering",
    };
    let mut text = Vec::new();
    match service {
        Some(s) => {
            for part in &s.parts {
                let mark = if part.ok {
                    "\u{2713}"
                } else {
                    "\u{2717} Not working:"
                };
                text.push(format!("{mark}  {}", what(&part.name)));
            }
            if s.parts.iter().any(|p| p.name == "trace" && !p.ok) {
                text.push(
                    "\nWindows is not passing on enough of what programs write, so something may be missed. \
                     Another program that records what the PC does can cause this. Restarting the PC may help."
                        .into(),
                );
            }
            text.push(format!("\nService version {}", s.version));
        }
        None => text.push("Nothing is being watched until it runs again.".into()),
    }
    let mut errors: Vec<&Entry> = service
        .iter()
        .flat_map(|s| &s.errors)
        .chain(tray_errors)
        .collect();
    errors.sort_by_key(|e| std::cmp::Reverse(e.last));
    if errors.is_empty() {
        text.push("No errors recorded.".into());
    } else {
        text.push("\nRecent errors:".into());
    }
    for e in errors.into_iter().take(8) {
        let os = e.os_error.map_or(String::new(), |n| format!(" (error {n})"));
        text.push(format!("  \u{2022}  {}{os}, {} times", e.code.as_str(), e.count));
    }
    (heading.into(), text.join("\n"), well)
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
        let words = if words.trim().is_empty() {
            "(nothing)"
        } else {
            &words
        };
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

/// Whether the installer was just run with its "connect once a day" box unticked. `now` is what it
/// left behind, "on" or "off" and when; `seen` is what it had left the last time this was asked.
/// A ticked box changes nothing, so an upgrade never undoes a choice made in the tray.
pub fn setup_said_offline(now: Option<&str>, seen: &str) -> bool {
    now.is_some_and(|now| now.starts_with("off") && now != seen)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Nearest;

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
                version: String::new(),
            }],
            debug_log: None,
            nearest: None,
            notices: vec![],
        };
        let (heading, text, well) = status_text(Some(&status), &[]);
        assert_eq!((heading.as_str(), well), ("Something is not working", false));
        assert!(text.contains("\u{2713}  Answering this app"), "{text}");
        assert!(text.contains("Not working:  Watching what programs"), "{text}");
        assert!(text.contains("trace (error 5), 3 times"));
        assert!(text.contains("Restarting the PC may help"), "{text}");
        let (heading, _, well) = status_text(None, &[]);
        assert!(heading.contains("not answering") && !well);
    }
    use crate::{engine::Alert, rules::Reason, sample::AppKey, window::Rewrite};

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
            places: vec![],
            version: None,
            drive_total: None,
            day: 0,
            rewritten: 0,
            hours: 0,
            rewriting: false,
            days: 0,
            at_least: false,
            known: vec![],
            problem: None,
            a_day: None,
        }
    }
    fn rewrite() -> Rewrite {
        Rewrite {
            path: r"C:\x.json".into(),
            written: 30_000_000_000,
            size: 40_000_000,
            hours: 6,
        }
    }

    #[test]
    fn alert_text_is_one_sentence() {
        let text = alert_sentence(&alert(vec![]));
        assert_eq!(
            text,
            "a.exe wrote 31 GB in a day; it normally writes about 200 MB."
        );
    }
    #[test]
    fn alert_mentions_rewriting_and_never_claims_ssd_writes() {
        let text = alert_sentence(&alert(vec![rewrite()]));
        assert!(text.contains("rewrote the same 40 MB 750 times over"), "{text}");
        assert!(!text.contains("SSD"));
        assert_eq!(text.matches(". ").count(), 0);
    }
    #[test]
    fn rewriting_alone_is_the_news_and_missed_writes_are_admitted() {
        let mut a = alert(vec![rewrite()]);
        (a.reason, a.rewriting, a.rewritten, a.hours) = (None, true, 2_400_000_000, 6);
        assert_eq!(
            alert_sentence(&a),
            "a.exe keeps saving the same files again and again: 2.4 GB in the last 24 hours this PC was on."
        );
        a.at_least = true;
        assert!(alert_sentence(&a).contains("at least 2.4 GB"));
        let text = alert_text(&a);
        assert!(text.body.contains("wrote at least 2.4 GB over"), "{}", text.body);
        assert!(text.body.contains("x.json: at least 30 GB into"), "{}", text.body);
        assert!(!text.body.contains("normally"), "{}", text.body);
    }
    #[test]
    fn a_habit_is_described_without_calling_it_a_fault() {
        let mut a = alert(vec![rewrite()]);
        (a.reason, a.rewriting, a.rewritten, a.hours) = (None, true, 24_000_000_000, 1);
        (a.days, a.a_day) = (5, Some(24_000_000_000));
        assert_eq!(
            alert_sentence(&a),
            "a.exe saves the same files again and again on most days. Details: tray icon, Alerts."
        );
        let text = alert_text(&a);
        assert_eq!(
            text.heading,
            "a.exe saves the same files again and again on most days"
        );
        assert!(
            text.body.starts_with("Worth a look: 24 GB every day"),
            "{}",
            text.body
        );
        for part in [
            "It saved the same files again and again on 5 of the 7 days up to this alert. WearWarden cannot see why.",
            "this PC was on (which can be more than one day), it",
            "choose \"This is expected\". If not",
        ] {
            assert!(text.body.contains(part), "{part} missing from {}", text.body);
        }
        a.a_day = Some(300_000_000_000);
        assert!(alert_text(&a).body.starts_with("Look into this soon: "));
        a.a_day = Some(6_000_000_000);
        let body = alert_text(&a).body;
        assert!(body.contains("You don't need to do anything."), "{body}");
        for word in ["wasted", "removing", "fix", "Fix"] {
            assert!(!body.contains(word), "{word} in {body}");
        }
        // When it is known why, nothing says that it is not.
        a.known = vec![crate::index::Explanation {
            publisher: "Acme".into(),
            program: "a.exe".into(),
            files: vec!["x.json".into()],
            what: "Its open tabs.".into(),
            avoidable: true,
            fix: None,
            cost: None,
            link: "https://x".into(),
        }];
        let body = alert_text(&a).body;
        assert!(
            body.contains("5 of the 7 days") && !body.contains("cannot see"),
            "{body}"
        );
        // How much it wrote today is another matter than on how many days it rewrote.
        a.reason = Some(Reason::DailyCap);
        let text = alert_text(&a);
        assert_eq!(text.heading, "a.exe wrote 31 GB in a day");
        assert!(text
            .body
            .contains("It saved the same files again and again on 5 of"));
    }
    #[test]
    fn an_alert_about_how_much_lists_the_folders_and_a_file_that_stands_out() {
        let mut a = alert(vec![]);
        assert!(!alert_text(&a).body.contains("Where"));
        let place = |file_written| {
            let mut place = Place::new(r"C:\Acme\big.db", file_written);
            place.written = 30_000_000_000;
            place
        };
        a.places = vec![place(20_000_000_000), place(1_000_000_000)];
        let body = alert_text(&a).body;
        let listed = "\nWhere most of it went:\n  \u{2022}  C:\\Acme\\: 30 GB, mostly big.db\n  \u{2022}  C:\\Acme\\: 30 GB";
        assert!(body.ends_with(listed), "{body}");
    }
    #[test]
    fn the_alert_window_names_files_and_keeps_their_folders_apart() {
        let text = alert_text(&alert(vec![rewrite(); 7]));
        assert_eq!(text.heading, "a.exe wrote 31 GB in a day");
        assert!(text.body.contains("normally writes about 200 MB a day"));
        assert!(text.body.contains("x.json: 30 GB into the same 40 MB"));
        assert!(text.body.contains("and 2 more") && !text.body.contains(r"C:\"));
        assert_eq!(text.paths.lines().count(), 7);
        let mut quiet = alert(vec![rewrite()]);
        (quiet.reason, quiet.rewriting) = (None, true);
        let text = alert_text(&quiet);
        assert_eq!(text.heading, "a.exe keeps saving the same files again and again");
        assert!(!text.body.contains("more"));
    }
    #[test]
    fn a_notice_says_what_to_do_or_which_version_solves_it() {
        let mut notice = Notice {
            problem: crate::index::Index::shipped().problems.remove(0),
            version: Some("1.5.0.0".into()),
            new: true,
        };
        let (heading, text) = notice_text(&notice);
        assert!(heading.contains("known to write more than it needs to"));
        assert!(text.contains("Uninstall") && text.contains("once more"), "{text}");
        notice.problem.fixed_in = Some("1.6".into());
        let (heading, text) = notice_text(&notice);
        assert!(heading.contains("An update solves"));
        assert!(
            text.contains("Solved in version 1.6. esrv_svc.exe on this PC is version 1.5.0.0."),
            "{text}"
        );
        assert!(!text.contains("Uninstall"));
        assert!(notice_sentence(&notice).contains("version 1.6 solves it"));
    }
    #[test]
    fn an_alert_says_what_is_known_of_its_program() {
        let mut a = alert(vec![]);
        let mut problem = crate::index::Index::shipped().problems.pop().unwrap();
        assert_eq!(problem.name, "Filen");
        a.problem = Some(problem.clone());
        let body = alert_text(&a).body;
        assert!(
            body.contains("known problem of Filen. About once a minute"),
            "{body}"
        );
        assert!(body.contains("What you can do: Pause syncs"), "{body}");
        problem.fixed_in = Some("4.0".into());
        a.problem = Some(problem);
        let body = alert_text(&a).body;
        assert!(
            body.contains("solved in version 4.0") && !body.contains("Pause"),
            "{body}"
        );
    }
    #[test]
    fn a_known_program_is_explained_with_what_changing_it_costs() {
        let mut a = alert(vec![rewrite()]);
        (a.reason, a.rewriting) = (None, true);
        assert!(alert_text(&a).body.contains("If you can do without"));
        a.known = vec![crate::index::Explanation {
            publisher: "Acme".into(),
            program: "a.exe".into(),
            files: vec!["x.json".into()],
            what: "Its open tabs.".into(),
            avoidable: false,
            fix: Some("Set the interval to 60000.".into()),
            cost: Some("A minute of tabs after a crash.".into()),
            link: "https://x".into(),
        }];
        let body = alert_text(&a).body;
        for part in [
            "x.json: 30 GB into",
            "Its open tabs. The program is made this way.",
            "What you can do: Set the interval to 60000.",
            "What that costs: A minute of tabs after a crash.",
        ] {
            assert!(body.contains(part), "{part} missing from {body}");
        }
        assert!(!body.contains("If you can do without"));
        a.known[0].avoidable = true;
        assert!(alert_text(&a)
            .body
            .contains("Most of this writing looks avoidable."));
    }

    #[test]
    fn an_alert_says_whether_the_drive_is_at_risk() {
        let mut a = alert(vec![rewrite()]);
        assert!(
            !alert_text(&a).body.contains("SSD"),
            "an older service does not say"
        );
        (a.reason, a.rewriting, a.a_day) = (None, true, Some(11_500_000_000));
        let body = alert_text(&a).body;
        assert!(
            body.starts_with(
                "Not a worry for your SSD: 11.5 GB every day would use about 0.7% of a typical 1 TB drive's \
                 rated life in a year. Smaller drives wear faster.\nIt is still wasted, so it is worth \
                 reporting to whoever makes the program.\n"
            ),
            "{body}"
        );
        a.at_least = true;
        assert!(alert_text(&a).body.contains("SSD: at least 11.5 GB every day"));
        a.a_day = Some(60_000_000_000);
        assert!(alert_text(&a).body.starts_with("Worth fixing when you can: "));
        a.a_day = Some(300_000_000_000);
        assert!(alert_text(&a).body.starts_with("Fix this soon: "));
    }
    #[test]
    fn a_big_day_may_have_been_a_download_so_nothing_is_called_wasted() {
        let mut a = alert(vec![]);
        for (a_day, start) in [
            (2_000_000_000, "Not a worry for your SSD: "),
            (60_000_000_000, "Worth a look if it happens often: "),
            (300_000_000_000, "Look into this soon if it goes on: "),
        ] {
            a.a_day = Some(a_day);
            let body = alert_text(&a).body;
            assert!(body.starts_with(start), "{body}");
            assert!(!body.contains("wasted"), "{body}");
        }
    }
    #[test]
    fn a_program_made_this_way_is_not_worth_reporting() {
        let mut a = alert(vec![rewrite()]);
        (a.reason, a.rewriting, a.a_day) = (None, true, Some(3_000_000_000));
        a.known = vec![crate::index::Explanation {
            publisher: "Acme".into(),
            program: "a.exe".into(),
            files: vec!["x.json".into()],
            what: "Its open tabs.".into(),
            avoidable: false,
            fix: None,
            cost: None,
            link: "https://x".into(),
        }];
        assert!(!alert_text(&a).body.contains("reporting"));
        a.known[0].avoidable = true;
        assert!(alert_text(&a).body.contains("worth reporting"));
    }

    fn status(ok: bool, nearest: Option<Nearest>) -> Status {
        Status {
            version: "0.2.0".into(),
            parts: vec![crate::report::Working {
                name: "trace".into(),
                ok,
            }],
            errors: vec![],
            debug_log: None,
            nearest,
            notices: vec![],
        }
    }

    #[test]
    fn the_tray_says_which_state_it_is_in() {
        let (state, tip) = tray_state(Some(&status(true, None)), 0);
        assert_eq!(
            (state, tip.as_str()),
            (TrayState::Watching, "WearWarden: watching")
        );
        let (state, tip) = tray_state(Some(&status(true, None)), 1);
        assert_eq!(state, TrayState::Alert);
        assert!(tip.contains("1 alert is waiting"), "{tip}");
        assert!(tray_state(Some(&status(true, None)), 2)
            .1
            .contains("2 alerts are"));
        // Not watching matters more than an old alert.
        assert_eq!(
            tray_state(Some(&status(false, None)), 1).0,
            TrayState::NotWatching
        );
        assert_eq!(tray_state(None, 0).0, TrayState::NotWatching);
    }
    #[test]
    fn a_program_on_its_way_to_an_alert_shows_in_the_tooltip_only() {
        let nearest = Nearest {
            program: format!("{}.exe", "\u{1F600}".repeat(200)),
            rewritten: 1_200_000_000,
            hours: 4,
        };
        let (state, tip) = tray_state(Some(&status(true, Some(nearest))), 0);
        assert_eq!(state, TrayState::Watching);
        assert!(tip.contains("1.2 of 2 GB, 4 of 6 hours"), "{tip}");
        // Windows cuts it off after this.
        assert!(tip.encode_utf16().count() < 128, "{tip}");
    }
    #[test]
    fn a_shared_alert_names_its_files_but_not_the_user() {
        let mut a = alert(vec![Rewrite {
            path: r"C:\Users\jsmith\AppData\Local\Acme\Default\History".into(),
            ..rewrite()
        }]);
        let mut place = Place::new(r"C:\Users\jsmith\AppData\Local\Acme\Cache\data_1", 20_000_000_000);
        place.written = 25_000_000_000;
        a.places = vec![place];
        let with = share_body("{}", "WearWarden 9.8.7, Windows 26300.1", &a, "");
        assert!(
            with.starts_with(&format!("{QUESTIONS}{{}}\n\nWearWarden 9.8.7, Windows 26300.1\n")),
            "{with}"
        );
        assert!(
            with.contains(r"%LOCALAPPDATA%\Acme\Default\History: 30 GB into the same 40 MB"),
            "{with}"
        );
        assert!(
            with.contains(r"%LOCALAPPDATA%\Acme\Cache\: 25 GB, mostly data_1"),
            "{with}"
        );
        assert!(!with.contains("jsmith"), "{with}");
    }
    #[test]
    fn a_report_from_the_app_names_every_file_and_not_the_user() {
        let file = |n| crate::window::Rewrite {
            path: format!(r"C:\Users\jsmith\AppData\Local\{}\{n}.db", "x".repeat(200)),
            written: 1,
            size: 1,
            hours: 1,
        };
        let a = alert((0..20).map(file).collect());
        let text = share_details("{}", "1.0.0", &a, "");
        assert!(text.starts_with("{}\n\n1.0.0\nAlert: "), "{text}");
        assert_eq!(text.matches(".db: ").count(), 20);
        assert!(!text.contains("jsmith"));
        assert!(!share_details("{}", "1.0.0", &alert(vec![]), "").contains("Files"));
    }
    #[test]
    fn a_shared_alert_fits_in_a_link() {
        let name = "\u{e9}".repeat(150);
        let mut a = alert(vec![]);
        for n in 0..50 {
            a.rewrites.push(Rewrite {
                path: format!(r"C:\ProgramData\{n}\{name}"),
                ..rewrite()
            });
        }
        a.rewrites.push(rewrite());
        let with = share_body("{}", "1.0.0", &a, "");
        assert!(share_url(&share_title(&a), &with).len() <= LONGEST_LINK);
        assert!(with.contains("x.json"), "a short one still fits: {with}");
        assert!(with.contains("more"), "says that some are missing: {with}");
    }
    #[test]
    fn an_alert_without_files_has_no_list_of_them() {
        let text = share_body("{}", "1.0.0", &alert(vec![]), "");
        assert_eq!(
            text,
            format!("{QUESTIONS}{{}}\n\n1.0.0\nAlert: a.exe wrote 31 GB in a day")
        );
    }
    #[test]
    fn a_file_far_below_its_folder_does_not_give_the_user_away() {
        let mut place = Place::new(r"C:\Users\x", 9_000_000_000);
        place.file = r"jsmith\AppData\Local\Acme\x.db".into();
        let mut a = alert(vec![]);
        a.places = vec![place];
        let text = share_body("{}", "1.0.0", &a, "");
        assert!(!text.contains("jsmith"), "{text}");
        assert!(text.contains(r"mostly %LOCALAPPDATA%\Acme\x.db"), "{text}");
    }
    #[test]
    fn a_user_folder_in_an_unusual_place_is_not_shown_either() {
        let mut a = alert(vec![rewrite()]);
        a.rewrites[0].path = r"D:\Profiles\jsmith\x.db".into();
        let text = share_body("{}", "1.0.0", &a, r"D:\Profiles\JSmith");
        assert!(
            text.contains(r"%USERPROFILE%\x.db") && !text.contains("jsmith"),
            "{text}"
        );
    }
    #[test]
    fn even_very_long_names_fit_in_a_link() {
        let mut a = alert(vec![rewrite()]);
        a.app.program = "\u{e9}".repeat(400);
        let text = share_body(&"\u{e9}".repeat(900), "1.0.0", &a, "");
        assert!(share_url(&share_title(&a), &text).len() <= LONGEST_LINK);
    }
    #[test]
    fn a_shared_alert_says_why_it_was_raised() {
        let mut a = alert(vec![]);
        (a.rewritten, a.hours, a.days, a.at_least) = (7_000_000_000, 5, 6, true);
        let text = share_body("{}", "1.0.0", &a, "");
        assert!(text.contains("7 GB, in 5 of those hours"), "{text}");
        assert!(text.contains("6 of 7") && text.contains("minimums"), "{text}");
    }
    #[test]
    fn expected_says_from_when_it_is_heard_again() {
        let mut a = alert(vec![]);
        assert!(expected_text(&a).ends_with("more than about 93 GB in a day"));
        (a.reason, a.rewriting) = (None, true);
        a.rewrites = vec![rewrite()];
        assert!(expected_text(&a).ends_with("other files, or this one gets more than about 15 GB an hour"));
        a.rewrites[0].hours = 0;
        assert!(expected_text(&a).contains("90 GB"), "nothing to divide by");
        a.rewrites.push(rewrite());
        assert!(expected_text(&a).ends_with("or one of these gets three times what it says above"));
    }
    #[test]
    fn share_url_contains_only_the_shown_text() {
        let url = share_url("x y", "a b&c=\"d\"\n");
        assert_eq!(
            url,
            "https://github.com/ALEX8642/wearwarden/issues/new?title=x%20y&body=a%20b%26c%3D%22d%22%0A"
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
    #[test]
    fn an_unticked_box_in_the_installer_counts_once() {
        let first = Some("off 2026-12-26 10:00:00");
        assert!(setup_said_offline(first, ""));
        // Turned on in the tray since: starting again must not turn it off.
        assert!(!setup_said_offline(first, "off 2026-12-26 10:00:00"));
        assert!(setup_said_offline(
            Some("off 2026-12-27 09:00:00"),
            "off 2026-12-26 10:00:00"
        ));
        assert!(!setup_said_offline(Some("on 2026-12-26 10:00:00"), ""));
        assert!(!setup_said_offline(None, ""));
    }
}
