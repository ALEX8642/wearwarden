//! The tray icon, its menu, and a timer that looks for new alerts.
use crate::{client, dialog, download, settings};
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
    engine::Alert,
    present::size,
    protocol::{Request, Response},
    rules::Sensitivity,
    sample::AppKey,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, SetTimer, TranslateMessage, MSG,
};

const POLL: Duration = Duration::from_secs(30);

fn notify(text: &str) {
    let _ = Toast::new("WearWarden").title("WearWarden").text1(text).show();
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
        None => "The WearWarden service is not running.".into(),
    };
    dialog::info(&format!("Most written in the last 7 days\n\n{text}"));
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

    let worker = shared.clone();
    std::thread::spawn(move || download::run(worker, notify));

    let mut announced = HashSet::new();
    let mut polled: Option<Instant> = None;
    unsafe { SetTimer(ptr::null_mut(), 0, 200, None) };
    let mut message: MSG = unsafe { mem::zeroed() };
    while unsafe { GetMessageW(&mut message, ptr::null_mut(), 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        if polled.is_none_or(|at| at.elapsed() >= POLL) {
            polled = Some(Instant::now());
            let found = alerts();
            list_excluded(&excluded, &mut excluded_items);
            open_alerts.set_text(format!("Alerts ({})", found.len()));
            for alert in found {
                if announced.insert(alert.id) {
                    notify(&wearwarden_core::present::alert_sentence(&alert));
                }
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
            settings::save(&s);
        }
    }
}
