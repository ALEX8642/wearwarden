//! Windows' own dialogs: an alert with its choices, sharing, questions and messages.
use crate::{
    form::{shield, wide},
    report_window, system,
};
use std::{mem, ptr};
use wearwarden_core::{
    engine::Alert,
    present::{
        alert_text, expected_text, is_about_volume, notice_text, share_body, share_details, share_title,
        share_url, size, SHARE_WARNING,
    },
    protocol::{Notice, Request, Response},
    report::fit_details,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::{Controls::*, Shell::ShellExecuteW, WindowsAndMessaging::*},
};

const EXPECTED: i32 = 101;
const SNOOZE: i32 = 102;
const SHARE: i32 = 103;
const EXCLUDE: i32 = 104;
const YES: i32 = 105;
const NO: i32 = 106;
const MORE: i32 = 107;
const SEND: i32 = 108;

#[derive(Default)]
struct Dialog<'a> {
    heading: &'a str,
    text: &'a str,
    /// Shown behind "Show folders".
    more: &'a str,
    footer: &'a str,
    /// A warning sign in place of the shield.
    warning: bool,
    /// The first is not the default: `safe` is.
    buttons: &'a [(i32, &'a str)],
    safe: i32,
    /// Buttons as a list, each with a line that explains it after a line break.
    explained: bool,
}

unsafe extern "system" fn opened(window: HWND, event: u32, _: WPARAM, _: LPARAM, icon: isize) -> i32 {
    if event == TDN_CREATED as u32 {
        unsafe {
            SendMessageW(window, WM_SETICON, ICON_SMALL as usize, icon);
            // It answers something the user just clicked, or tells them something new.
            SetForegroundWindow(window);
        }
    }
    0
}

impl Dialog<'_> {
    /// The button chosen, or IDCANCEL if it was closed.
    fn show(&self) -> i32 {
        let labels: Vec<Vec<u16>> = self.buttons.iter().map(|(_, label)| wide(label)).collect();
        let buttons: Vec<TASKDIALOG_BUTTON> = self
            .buttons
            .iter()
            .zip(&labels)
            .map(|((id, _), label)| TASKDIALOG_BUTTON {
                nButtonID: *id,
                pszButtonText: label.as_ptr(),
            })
            .collect();
        let [title, heading, text, more, footer, show, hide] = [
            "WearWarden",
            self.heading,
            self.text,
            self.more,
            self.footer,
            "Show folders",
            "Hide folders",
        ]
        .map(wide);
        let mut choice = IDCANCEL;
        unsafe {
            let (large, small) = (
                shield(GetSystemMetrics(SM_CXICON)),
                shield(GetSystemMetrics(SM_CXSMICON)),
            );
            let mut config: TASKDIALOGCONFIG = mem::zeroed();
            config.cbSize = mem::size_of::<TASKDIALOGCONFIG>() as u32;
            config.dwFlags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT;
            config.pszWindowTitle = title.as_ptr();
            config.pszMainInstruction = heading.as_ptr();
            config.pszContent = text.as_ptr();
            if self.warning {
                config.Anonymous1.pszMainIcon = TD_WARNING_ICON;
            } else {
                config.dwFlags |= TDF_USE_HICON_MAIN;
                config.Anonymous1.hMainIcon = large;
            }
            if !self.more.is_empty() {
                config.dwFlags |= TDF_EXPAND_FOOTER_AREA;
                config.pszExpandedInformation = more.as_ptr();
                config.pszCollapsedControlText = show.as_ptr();
                config.pszExpandedControlText = hide.as_ptr();
            }
            if !self.footer.is_empty() {
                config.pszFooter = footer.as_ptr();
            }
            if self.explained {
                config.dwFlags |= TDF_USE_COMMAND_LINKS;
            }
            if self.explained || buttons.is_empty() {
                config.dwCommonButtons = TDCBF_CLOSE_BUTTON;
            }
            if !buttons.is_empty() {
                config.cButtons = buttons.len() as u32;
                config.pButtons = buttons.as_ptr();
                config.nDefaultButton = self.safe;
            }
            config.pfCallback = Some(opened);
            config.lpCallbackData = small as isize;
            TaskDialogIndirect(&config, &mut choice, ptr::null_mut(), ptr::null_mut());
            DestroyIcon(large);
            DestroyIcon(small);
        }
        choice
    }
}

pub fn info(heading: &str, text: &str) {
    Dialog {
        heading,
        text,
        ..Default::default()
    }
    .show();
}

/// A question about something going wrong or being lost. `no` is the default.
pub fn warn(heading: &str, text: &str, yes: &str, no: &str) -> bool {
    Dialog {
        heading,
        text,
        warning: true,
        buttons: &[(YES, yes), (NO, no)],
        safe: NO,
        ..Default::default()
    }
    .show()
        == YES
}

/// A question, with `no` as the safe default.
pub fn confirm(heading: &str, text: &str, yes: &str, no: &str) -> bool {
    Dialog {
        heading,
        text,
        buttons: &[(YES, yes), (NO, no)],
        safe: NO,
        ..Default::default()
    }
    .show()
        == YES
}

/// Show one alert and act on the choice.
pub fn alert(alert: &Alert, ask: impl Fn(Request) -> Option<Response>, exclude: impl FnOnce()) {
    let text = alert_text(alert);
    let expected = expected_text(alert);
    let mut buttons: Vec<(i32, &str)> = vec![(EXPECTED, &expected), (SNOOZE, "Snooze for a week")];
    let known = alert.known.first().map(|k| &k.link);
    let link = known.or(alert.problem.as_ref().map(|p| &p.link));
    if link.is_some() {
        buttons.push((MORE, "Read more\nOpens the measurements on GitHub"));
    }
    // Unsigned programs are never shared or excluded.
    if alert.app.publisher.is_some() {
        if is_about_volume(alert) {
            buttons.push((
                EXCLUDE,
                "Ignore how much it writes\nRewriting the same files still raises an alert",
            ));
        }
        buttons.push((
            SEND,
            "Send a report\u{2026}\nPrivate, no account needed. You see all of it first. Also snoozes this for a week",
        ));
        buttons.push((
            SHARE,
            "Discuss on GitHub\u{2026}\nPublic, with your own account. You see all of it first. Also snoozes this for a week",
        ));
    }
    let footer = alert.drive_total.map_or(String::new(), |total| {
        format!(
            "For scale: your system drive has written {} in its life.",
            size(total)
        )
    });
    let choice = Dialog {
        heading: &text.heading,
        text: &text.body,
        more: &text.paths,
        footer: &footer,
        warning: true,
        buttons: &buttons,
        safe: IDCLOSE,
        explained: true,
    }
    .show();
    match choice {
        EXPECTED => answer(Request::Expected(alert.id), ask),
        SNOOZE => answer(Request::Snooze(alert.id), ask),
        SEND => {
            if let Some((text, seen_with, home)) = to_share(alert, &ask) {
                if report_window::alert(
                    alert,
                    &fit_details(&share_details(&text, &seen_with, alert, &home)),
                ) {
                    answer(Request::Snooze(alert.id), ask);
                }
            }
        }
        SHARE => share(alert, ask),
        MORE => {
            if let Some(link) = link {
                open(link);
            }
        }
        EXCLUDE => {
            exclude();
            answer(Request::Dismiss(alert.id), ask);
        }
        _ => {}
    }
}

/// A known problem of a program that runs here.
pub fn notice(notice: &Notice) {
    let (heading, text) = notice_text(notice);
    if (Dialog {
        heading: &heading,
        text: &text,
        buttons: &[(MORE, "Read more on GitHub"), (NO, "Close")],
        safe: NO,
        ..Default::default()
    })
    .show()
        == MORE
    {
        open(&notice.problem.link);
    }
}

fn answer(request: Request, ask: impl Fn(Request) -> Option<Response>) {
    if ask(request) != Some(Response::Ok) {
        info(
            "Your answer could not be saved",
            "Please try again later from the tray menu. The disk may be full, or the WearWarden \
             service may not be running.",
        );
    }
}

/// What the service says of the alert, what it was seen with, and the user's folder.
fn to_share(alert: &Alert, ask: impl Fn(Request) -> Option<Response>) -> Option<(String, String, String)> {
    let Some(Response::Text(Some(text))) = ask(Request::ShareText(alert.id)) else {
        info(
            "This alert cannot be shared",
            "It is no longer open, or its program is not signed.",
        );
        return None;
    };
    let seen_with = format!(
        "WearWarden {}, Windows {}",
        env!("CARGO_PKG_VERSION"),
        system::windows_version()
    );
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    Some((text, seen_with, home))
}

fn share(alert: &Alert, ask: impl Fn(Request) -> Option<Response>) {
    let Some((text, seen_with, home)) = to_share(alert, &ask) else {
        return;
    };
    let text = share_body(&text, &seen_with, alert, &home);
    if confirm(
        "This is everything that will be sent",
        &format!("{text}\n\n{SHARE_WARNING}"),
        "Open GitHub",
        "Cancel",
    ) {
        if open(&share_url(&share_title(alert), &text)) {
            answer(Request::Snooze(alert.id), ask);
        } else {
            info(
                "GitHub could not be opened",
                "Windows found no browser to open it with. The alert is still there.",
            );
        }
    }
}

/// Open a link or folder with whatever Windows uses for it. Whether that worked.
pub fn open(target: &str) -> bool {
    let (verb, target) = (wide("open"), wide(target));
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            ptr::null(),
            ptr::null(),
            1,
        )
    };
    // Up to 32 is an error.
    result as usize > 32
}
