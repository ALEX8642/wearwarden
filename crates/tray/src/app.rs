//! The tray icon, its menu, and a timer that looks for new alerts.
use crate::{about, client, dialog, download, report_window, send, settings, system};
use std::{
    collections::HashSet,
    mem, ptr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri_winrt_notification::Toast;
use tray_icon::{
    menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu},
    Icon, TrayIconBuilder,
};
use wearwarden_core::{
    diag::Code,
    engine::Alert,
    present::{size, status_text},
    protocol::{Request, Response},
    recorder,
    rules::Sensitivity,
    sample::AppKey,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, SetTimer, TranslateMessage, MSG,
};

const POLL: Duration = Duration::from_secs(30);

fn notify(text: &str) {
    if Toast::new("WearWarden")
        .title("WearWarden")
        .text1(text)
        .show()
        .is_err()
    {
        recorder::fault(Code::Notify, None);
    }
}

fn icon() -> Icon {
    let decoder = png::Decoder::new(std::io::Cursor::new(include_bytes!(
        "../../../assets/icon-32.png"
    )));
    let mut reader = decoder.read_info().expect("built-in icon");
    let mut pixels = vec![0; reader.output_buffer_size().expect("built-in icon")];
    let frame = reader.next_frame(&mut pixels).expect("built-in icon");
    pixels.truncate(frame.buffer_size());
    Icon::from_rgba(pixels, frame.width, frame.height).expect("built-in icon is RGBA")
}

fn ask(request: Request) -> Option<Response> {
    client::ask(&request).ok()
}

fn alerts() -> Vec<Alert> {
    match ask(Request::GetAlerts) {
        Some(Response::Alerts(a)) => a,
        _ => Vec::new(),
    }
}

/// Add any newly excluded program to the submenu; unchecking one takes it off the list.
fn list_excluded(menu: &Submenu, items: &mut Vec<(AppKey, CheckMenuItem)>) {
    let Some(Response::Apps(apps)) = ask(Request::GetExclusions) else {
        return;
    };
    for (app, item) in items.iter() {
        item.set_checked(apps.contains(app));
    }
    for app in apps {
        if items.iter().any(|(known, _)| *known == app) {
            continue;
        }
        let item = CheckMenuItem::new(&app.program, true, true, None);
        if menu.append(&item).is_ok() {
            items.push((app, item));
        }
    }
}

fn show_top() {
    let text = match ask(Request::GetTop) {
        Some(Response::Top(top)) if !top.is_empty() => top
            .iter()
            .map(|(app, bytes)| format!("{}    {}", size(*bytes), app.program))
            .collect::<Vec<_>>()
            .join("\n"),
        Some(_) => "Nothing recorded yet.".into(),
        None => return unreachable_service(),
    };
    dialog::info(&format!("Most written in the last 7 days\n\n{text}"));
}

fn unreachable_service() {
    let question = "The WearWarden service is not responding.\n\nReport this problem?";
    if dialog::confirm(question) {
        report_window::show();
    }
}

fn show_status() {
    let Some(Response::Status(status)) = ask(Request::GetStatus) else {
        dialog::info(&status_text(None, &recorder::errors()));
        return unreachable_service();
    };
    dialog::info(&status_text(Some(&status), &recorder::errors()));
}

/// Asked once, and No is the default.
fn ask_about_reports(shared: &Mutex<settings::Settings>) {
    let Ok(mut s) = shared.lock() else { return };
    if s.auto_reports.is_some() {
        return;
    }
    s.auto_reports = Some(dialog::confirm(
        "Send error reports automatically?\n\nIf WearWarden itself fails, it can send the error \
         code, its version and your Windows build to its developer. No file paths, program names \
         or personal details. You can change this in the tray menu.",
    ));
    settings::save(&s);
}

pub fn run() {
    let shared = Arc::new(Mutex::new(settings::load()));
    let choices = shared.lock().map(|s| s.clone()).unwrap_or_default();

    let open_alerts = MenuItem::new("Alerts", true, None);
    let top = MenuItem::new("Top writers this week", true, None);
    let levels = [
        (Sensitivity::Quiet, CheckMenuItem::new("Quiet", true, false, None)),
        (
            Sensitivity::Normal,
            CheckMenuItem::new("Normal", true, false, None),
        ),
        (
            Sensitivity::Sensitive,
            CheckMenuItem::new("Sensitive", true, false, None),
        ),
    ];
    for (level, item) in &levels {
        item.set_checked(*level == choices.sensitivity);
    }
    let sensitivity = Submenu::new("Sensitivity", true);
    let excluded = Submenu::new("Excluded programs", true);
    let mut excluded_items: Vec<(AppKey, CheckMenuItem)> = Vec::new();
    let download_list = CheckMenuItem::new("Download community list", true, choices.download_list, None);
    let check_updates = CheckMenuItem::new("Check for updates", true, choices.check_updates, None);
    let delete = MenuItem::new("Delete history\u{2026}", true, None);
    let status = MenuItem::new("Status", true, None);
    let debug = CheckMenuItem::new("Debug logging (24 hours)", true, false, None);
    let auto_reports = CheckMenuItem::new("Send error reports automatically", true, false, None);
    let report = MenuItem::new("Report a problem\u{2026}", true, None);
    let about = MenuItem::new("About WearWarden", true, None);
    let quit = MenuItem::new("Quit", true, None);
    let menu = Menu::new();
    let built = levels
        .iter()
        .try_for_each(|(_, item)| sensitivity.append(item))
        .and_then(|()| {
            menu.append_items(&[
                &open_alerts,
                &top,
                &PredefinedMenuItem::separator(),
                &sensitivity,
                &excluded,
                &download_list,
                &check_updates,
                &delete,
                &PredefinedMenuItem::separator(),
                &status,
                &debug,
                &auto_reports,
                &report,
                &about,
                &PredefinedMenuItem::separator(),
                &quit,
            ])
        });
    built.expect("tray menu");
    let _tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("WearWarden")
        .with_icon(icon())
        .build()
        .expect("tray icon");

    ask_about_reports(&shared);
    auto_reports.set_checked(shared.lock().is_ok_and(|s| s.auto_reports == Some(true)));

    let worker = shared.clone();
    std::thread::spawn(move || download::run(worker, notify));

    let mut announced = HashSet::new();
    let mut polled: Option<Instant> = None;
    let mut debug_until: Option<Instant> = None;
    let mut misses = 0u32;
    unsafe { SetTimer(ptr::null_mut(), 0, 200, None) };
    let mut message: MSG = unsafe { mem::zeroed() };
    while unsafe { GetMessageW(&mut message, ptr::null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        if polled.is_none_or(|at| at.elapsed() >= POLL) {
            polled = Some(Instant::now());
            // One miss can be the service still starting.
            misses = match ask(Request::GetStatus) {
                Some(_) => 0,
                None => misses.saturating_add(1),
            };
            if misses == 2 {
                recorder::fault(Code::ServiceUnreachable, system::service_state());
            }
            debug.set_checked(debug_until.is_some_and(|until| Instant::now() < until));
            let found = alerts();
            list_excluded(&excluded, &mut excluded_items);
            open_alerts.set_text(format!("Alerts ({})", found.len()));
            let new: Vec<_> = found.iter().filter(|a| announced.insert(a.id)).collect();
            // After a restart, all that is still unanswered comes at once.
            match new[..] {
                [_, _, _, ..] => notify(&format!("{} alerts are waiting for an answer.", new.len())),
                _ => new
                    .iter()
                    .for_each(|a| notify(&wearwarden_core::present::alert_sentence(a))),
            }
        }
        let Ok(event) = MenuEvent::receiver().try_recv() else {
            continue;
        };
        let id = event.id();
        if id == open_alerts.id() {
            let found = alerts();
            if found.is_empty() {
                dialog::info("No alerts.");
            }
            for alert in &found {
                dialog::alert(alert, ask, || {
                    if let Ok(mut s) = shared.lock() {
                        s.set_excluded(&alert.app, true);
                        settings::save(&s);
                        ask(s.exclusions());
                    }
                });
            }
            polled = None;
        } else if id == top.id() {
            show_top();
        } else if id == delete.id() {
            if dialog::confirm("Delete all recorded history on this PC?") {
                ask(Request::DeleteHistory);
            }
        } else if id == status.id() {
            show_status();
        } else if id == report.id() {
            report_window::show();
        } else if id == about.id() {
            about::show();
        } else if id == debug.id() {
            let on = debug.is_checked();
            debug_until = on.then(|| Instant::now() + Duration::from_secs(86_400));
            recorder::set_debug(on);
            ask(Request::SetDebug(on));
        } else if id == quit.id() {
            break;
        } else {
            let Ok(mut s) = shared.lock() else { continue };
            if let Some((app, item)) = excluded_items.iter().find(|(_, item)| id == item.id()) {
                s.set_excluded(app, item.is_checked());
                ask(s.exclusions());
            }
            if let Some((level, _)) = levels.iter().find(|(_, item)| id == item.id()) {
                s.sensitivity = *level;
                for (other, item) in &levels {
                    item.set_checked(other == level);
                }
                ask(Request::SetSensitivity(*level));
            }
            s.download_list = download_list.is_checked();
            s.check_updates = check_updates.is_checked();
            if id == auto_reports.id() {
                s.auto_reports = Some(auto_reports.is_checked());
                if auto_reports.is_checked() {
                    std::thread::spawn(|| {
                        send::queue_automatic();
                        send::flush();
                    });
                }
            }
            settings::save(&s);
        }
    }
}
