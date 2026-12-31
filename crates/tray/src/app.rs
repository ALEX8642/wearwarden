//! The tray icon, its menu, and a timer that looks for new alerts.
use crate::{about, client, dialog, download, report_window, send, settings, system, top_window};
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
    logo,
    present::{status_text, tray_state, TrayState},
    protocol::{Notice, Request, Response, Status},
    recorder,
    rules::Sensitivity,
    sample::AppKey,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, SetTimer, TranslateMessage, MSG,
};

const RELEASE: &str = "https://github.com/ALEX8642/wearwarden/releases/tag/v";
const POLL: Duration = Duration::from_secs(30);

/// Whether Windows took it.
fn notify(text: &str) -> bool {
    let failed = Toast::new("WearWarden")
        .title("WearWarden")
        .text1(text)
        .show()
        .is_err();
    if failed {
        recorder::fault(Code::Notify, None);
    }
    !failed
}

fn icon(state: TrayState) -> Icon {
    let decoder = png::Decoder::new(std::io::Cursor::new(include_bytes!(
        "../../../assets/icon-32.png"
    )));
    let mut reader = decoder.read_info().expect("built-in icon");
    let mut pixels = vec![0; reader.output_buffer_size().expect("built-in icon")];
    let frame = reader.next_frame(&mut pixels).expect("built-in icon");
    pixels.truncate(frame.buffer_size());
    logo::mark(&mut pixels, frame.width as usize, state);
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

pub fn show_top() {
    match ask(Request::GetTop) {
        Some(Response::Top { apps, days }) => top_window::show(&apps, days),
        _ => show_status(),
    }
}

pub fn show_status() {
    let status = match ask(Request::GetStatus) {
        Some(Response::Status(status)) => Some(status),
        _ => None,
    };
    let (heading, text, well) = status_text(status.as_ref(), &recorder::errors());
    if well {
        dialog::info(&heading, &text);
    } else if dialog::warn(&heading, &text, "Report a problem", "Close") {
        report_window::show();
    }
}

/// Says where to find WearWarden, as nothing else shows that it runs.
pub fn show_running(first: bool) {
    let heading = if first {
        "WearWarden works in the background"
    } else {
        "WearWarden is already running"
    };
    let text = "It shows a notification if a program keeps writing more than it \
                should. That can take a day or longer.\n\n\
                To see what it has counted, click the shield in the notification area, next to the clock. It \
                can be behind the small arrow there.";
    if dialog::confirm(heading, text, "Show top writers", "Close") {
        show_top();
    }
}

/// Asked once, and No is the default.
pub fn ask_about_reports(shared: &Mutex<settings::Settings>) {
    let Ok(mut s) = shared.lock() else { return };
    if s.auto_reports.is_some() {
        return;
    }
    s.auto_reports = Some(dialog::confirm(
        "Send error reports automatically?",
        "If WearWarden itself fails, it can send the error code, its version and your Windows \
         build to its developer. No file paths, program names or personal details.\n\n\
         You can change this in the tray menu, under Settings.",
        "Send automatically",
        "Don't send",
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
    let settings_menu = Submenu::new("Settings", true);
    let menu = Menu::new();
    let built = levels
        .iter()
        .try_for_each(|(_, item)| sensitivity.append(item))
        .and_then(|()| {
            settings_menu.append_items(&[
                &sensitivity,
                &excluded,
                &PredefinedMenuItem::separator(),
                &download_list,
                &check_updates,
                &auto_reports,
                &debug,
                &PredefinedMenuItem::separator(),
                &delete,
            ])
        })
        .and_then(|()| {
            menu.append_items(&[
                &open_alerts,
                &top,
                &status,
                &PredefinedMenuItem::separator(),
                &settings_menu,
                &PredefinedMenuItem::separator(),
                &report,
                &about,
                &PredefinedMenuItem::separator(),
                &quit,
            ])
        });
    built.expect("tray menu");
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu.clone()))
        .with_tooltip("WearWarden")
        .with_icon(icon(TrayState::Watching))
        .build()
        .expect("tray icon");

    if choices.auto_reports.is_none() {
        show_running(true);
    }
    ask_about_reports(&shared);
    auto_reports.set_checked(shared.lock().is_ok_and(|s| s.auto_reports == Some(true)));

    let available = Arc::new(Mutex::new(None));
    let (worker, found) = (shared.clone(), available.clone());
    std::thread::spawn(move || download::run(worker, found, notify));
    let get_update = MenuItem::new("", true, None);
    let mut offered: Option<String> = None;
    let installed = system::Installed::now();

    let mut announced = HashSet::new();
    let mut polled: Option<Instant> = None;
    let mut debug_until: Option<Instant> = None;
    let mut misses = 0u32;
    let mut shown = (TrayState::Watching, String::new());
    let mut notices: Vec<Notice> = Vec::new();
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
            let status = match ask(Request::GetStatus) {
                Some(Response::Status(status)) => Some(status),
                _ => None,
            };
            misses = if status.is_some() {
                0
            } else {
                misses.saturating_add(1)
            };
            if misses == 2 {
                recorder::fault(Code::ServiceUnreachable, system::service_state());
            }
            // An update nobody watched replaced this program: go on as the new one.
            let updated = |s: &Status| s.version != env!("CARGO_PKG_VERSION");
            if status.as_ref().is_some_and(updated) && installed.start_if_replaced() {
                break;
            }
            let latest = available.lock().map_or(None, |a| a.clone());
            if latest != offered {
                get_update.set_text(format!(
                    "Get WearWarden {}\u{2026}",
                    latest.as_deref().unwrap_or("")
                ));
                if offered.is_some() || menu.insert(&get_update, 0).is_ok() {
                    offered = latest;
                }
            }
            debug.set_checked(debug_until.is_some_and(|until| Instant::now() < until));
            let found = alerts();
            if misses != 1 {
                let state = tray_state(status.as_ref(), found.len());
                if state != shown {
                    let set = tray.set_icon(Some(icon(state.0)));
                    if set.and(tray.set_tooltip(Some(&state.1))).is_ok() {
                        shown = state;
                    }
                }
            }
            list_excluded(&excluded, &mut excluded_items);
            // Not an alert, so the icon stays as it is.
            notices = status.map(|s| s.notices).unwrap_or_default();
            for new in notices.iter().filter(|n| n.new) {
                if notify(&wearwarden_core::present::notice_sentence(new)) {
                    ask(Request::Told {
                        id: new.problem.id(),
                        read: false,
                    });
                }
            }
            open_alerts.set_text(format!("Alerts ({})", found.len() + notices.len()));
            let new: Vec<_> = found.iter().filter(|a| announced.insert(a.id)).collect();
            // After a restart, all that is still unanswered comes at once.
            match new[..] {
                [_, _, _, ..] => {
                    notify(&format!("{} alerts are waiting for an answer.", new.len()));
                }
                _ => {
                    for alert in new {
                        notify(&wearwarden_core::present::alert_sentence(alert));
                    }
                }
            }
        }
        let Ok(event) = MenuEvent::receiver().try_recv() else {
            continue;
        };
        let id = event.id();
        if id == get_update.id() {
            if let Some(version) = &offered {
                dialog::open(&format!("{RELEASE}{version}"));
            }
        } else if id == open_alerts.id() {
            let found = alerts();
            if found.is_empty() && notices.is_empty() {
                dialog::info("No alerts", "Nothing has been writing more than it should.");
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
            for notice in notices.drain(..) {
                dialog::notice(&notice);
                ask(Request::Told {
                    id: notice.problem.id(),
                    read: true,
                });
            }
            polled = None;
        } else if id == top.id() {
            show_top();
        } else if id == delete.id() {
            if dialog::warn(
                "Delete all recorded history?",
                "WearWarden forgets what is normal for each program on this PC, what you called \
                 expected, and any open alerts. It then needs about a week to learn it again.",
                "Delete",
                "Cancel",
            ) {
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
