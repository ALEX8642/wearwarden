//! Plain Windows dialogs: an alert with its choices, sharing, and messages.
use std::{mem, ptr};
use wearwarden_core::{
    engine::Alert,
    present::{alert_sentence, share_url, size, SHARE_WARNING},
    protocol::{Request, Response},
};
use windows_sys::Win32::UI::{
    Controls::*,
    Shell::ShellExecuteW,
    WindowsAndMessaging::{MessageBoxW, IDCANCEL, IDYES, MB_DEFBUTTON2, MB_ICONINFORMATION, MB_YESNO},
};

const TITLE: &str = "WearWarden";
const EXPECTED: i32 = 101;
const SNOOZE: i32 = 102;
const SHARE: i32 = 103;
const EXCLUDE: i32 = 104;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn info(text: &str) {
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            wide(text).as_ptr(),
            wide(TITLE).as_ptr(),
            MB_ICONINFORMATION,
        )
    };
}

/// Yes or no, with No as the safe default.
pub fn confirm(text: &str) -> bool {
    let flags = MB_YESNO | MB_DEFBUTTON2 | MB_ICONINFORMATION;
    unsafe { MessageBoxW(ptr::null_mut(), wide(text).as_ptr(), wide(TITLE).as_ptr(), flags) == IDYES }
}

fn details(alert: &Alert) -> String {
    let mut text = format!(
        "Publisher: {}\n",
        alert.app.publisher.as_deref().unwrap_or("not signed")
    );
    for r in alert.rewrites.iter().take(5) {
        text += &format!(
            "\n{}\n    wrote {}, file is {}",
            r.path,
            size(r.written),
            size(r.size)
        );
    }
    if let Some(total) = alert.drive_total {
        text += &format!(
            "\n\nFor context, your system drive has written {} in its life.",
            size(total)
        );
    }
    text
}

/// Show one alert and act on the choice.
pub fn alert(alert: &Alert, ask: impl Fn(Request) -> Option<Response>, exclude: impl FnOnce()) {
    let (title, heading, body) = (wide(TITLE), wide(&alert_sentence(alert)), wide(&details(alert)));
    let labels = [
        wide("Expected"),
        wide("Snooze a week"),
        wide("Share\u{2026}"),
        wide("Don't warn about its volume"),
    ];
    let mut buttons: Vec<TASKDIALOG_BUTTON> = [EXPECTED, SNOOZE]
        .into_iter()
        .zip(&labels)
        .map(|(id, label)| TASKDIALOG_BUTTON {
            nButtonID: id,
            pszButtonText: label.as_ptr(),
        })
        .collect();
    // Unsigned programs are never shared.
    if alert.app.publisher.is_some() {
        buttons.push(TASKDIALOG_BUTTON {
            nButtonID: SHARE,
            pszButtonText: labels[2].as_ptr(),
        });
        buttons.push(TASKDIALOG_BUTTON {
            nButtonID: EXCLUDE,
            pszButtonText: labels[3].as_ptr(),
        });
    }
    let mut choice = IDCANCEL;
    unsafe {
        let mut config: TASKDIALOGCONFIG = mem::zeroed();
        config.cbSize = mem::size_of::<TASKDIALOGCONFIG>() as u32;
        config.dwFlags = TDF_ALLOW_DIALOG_CANCELLATION | TDF_SIZE_TO_CONTENT;
        config.dwCommonButtons = TDCBF_CLOSE_BUTTON;
        config.pszWindowTitle = title.as_ptr();
        config.pszMainInstruction = heading.as_ptr();
        config.pszContent = body.as_ptr();
        config.cButtons = buttons.len() as u32;
        config.pButtons = buttons.as_ptr();
        if TaskDialogIndirect(&config, &mut choice, ptr::null_mut(), ptr::null_mut()) < 0 {
            return;
        }
    }
    match choice {
        EXPECTED => drop(ask(Request::Expected(alert.id))),
        SNOOZE => drop(ask(Request::Snooze(alert.id))),
        SHARE => share(alert.id, ask),
        EXCLUDE => {
            exclude();
            drop(ask(Request::Snooze(alert.id)));
        }
        _ => {}
    }
}

fn share(id: u64, ask: impl Fn(Request) -> Option<Response>) {
    let Some(Response::Text(Some(text))) = ask(Request::ShareText(id)) else {
        info("This alert cannot be shared.");
        return;
    };
    let question = format!("This is everything that will be sent:\n\n{text}\n\n{SHARE_WARNING}\n\nOpen it?");
    if confirm(&question) {
        open(&share_url(&text));
    }
}

/// Open a link or folder with whatever Windows uses for it.
pub fn open(target: &str) {
    let (verb, target) = (wide("open"), wide(target));
    unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            ptr::null(),
            ptr::null(),
            1,
        )
    };
}
