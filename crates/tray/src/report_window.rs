//! "Report a problem", and a report about an alert: optional boxes and one button.
use crate::{
    dialog,
    form::{Form, CLOSE, EDGE},
    send,
};
use wearwarden_core::{
    engine::Alert,
    present::preview_text,
    report::{CONTACT, DESCRIPTION},
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{Input::KeyboardAndMouse::SetFocus, WindowsAndMessaging::*},
};

const SEND: usize = 11;
const PREVIEW: usize = 12;
const WIDTH: i32 = 440;
const EM_SETLIMITTEXT: u32 = 0xC5;
const SS_ENDELLIPSIS: u32 = 0x4000;

fn typed(edit: HWND, most: usize) -> String {
    let mut buffer = vec![0u16; most + 1];
    let n = unsafe { GetWindowTextW(edit, buffer.as_mut_ptr(), buffer.len() as i32) };
    String::from_utf16_lossy(&buffer[..n.max(0) as usize])
}

/// Show all that a report about this alert holds, until it is sent or closed. Returns whether it was
/// sent or waits to be.
pub fn alert(alert: &Alert, details: &str) -> bool {
    let Some(form) = Form::new("Send a report", WIDTH, 432, None) else {
        return false;
    };
    let inside = WIDTH - 2 * EDGE;
    let label = |text: &str, y, h| form.add("STATIC", text, 0, 0, EDGE, y, inside, h);
    let edit_style = WS_BORDER | WS_TABSTOP;
    // Longer names end in dots.
    form.heading(&format!("Report {}", alert.app.program), SS_ENDELLIPSIS, 16);
    label(
        "What were you doing when it wrote this much, and does it happen often? (optional)",
        48,
        32,
    );
    let lines = (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32;
    let said = form.add("EDIT", "", edit_style | lines, 0, EDGE, 82, inside, 62);
    label("Email or GitHub name, if you want an answer (optional)", 154, 16);
    let contact = form.add(
        "EDIT",
        "",
        edit_style | ES_AUTOHSCROLL as u32,
        0,
        EDGE,
        172,
        inside,
        22,
    );
    unsafe {
        SendMessageW(said, EM_SETLIMITTEXT, DESCRIPTION, 0);
        SendMessageW(contact, EM_SETLIMITTEXT, CONTACT, 0);
    }
    label("This is sent too:", 206, 16);
    let shown = WS_BORDER | WS_TABSTOP | WS_VSCROLL | (ES_MULTILINE | ES_READONLY) as u32;
    let text = details.replace('\n', "\r\n");
    form.add("EDIT", &text, shown, 0, EDGE, 224, inside, 154);
    label(
        "It goes to a private list only WearWarden's maintainer reads, along with your Windows build.",
        386,
        32,
    );
    form.button("Send report", SEND);
    unsafe { SetFocus(said) };
    let mut body = None;
    form.run(|_| {
        let (said, contact) = (typed(said, DESCRIPTION), typed(contact, CONTACT));
        body = Some(send::alert(&alert.app.program, &said, &contact, details));
        false
    });
    drop(form);
    body.is_some_and(|body| {
        submit(
            &body,
            "Thank you. It helps find programs that wear SSDs for nothing.",
        )
    })
}

/// Show the window until it is sent or closed.
pub fn show() {
    let Some(form) = Form::new("Report a problem", WIDTH, 232, None) else {
        return;
    };
    let inside = WIDTH - 2 * EDGE;
    form.heading("What went wrong?", 0, 16);
    let box_style = WS_BORDER | WS_TABSTOP | (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32;
    let edit = form.add("EDIT", "", box_style, 0, EDGE, 48, inside, 118);
    unsafe { SendMessageW(edit, EM_SETLIMITTEXT, DESCRIPTION, 0) };
    form.add(
        "STATIC",
        "You can leave this empty. Your version, Windows build and recent error codes are \
         included, but no file paths or program names.",
        0,
        0,
        EDGE,
        176,
        inside,
        40,
    );
    form.button("Send report", SEND);
    form.button("See what's sent", PREVIEW);
    let text = || typed(edit, DESCRIPTION);
    unsafe { SetFocus(edit) };
    let mut body = None;
    let mut health = None;
    form.run(|id| {
        let report = health.get_or_insert_with(send::Health::now).report(&text());
        if id == PREVIEW {
            preview(&form, &preview_text(&report));
            unsafe { SetFocus(edit) };
            return true;
        }
        body = Some(report);
        false
    });
    drop(form);
    if let Some(body) = body {
        submit(&body, "Thank you. It helps fix WearWarden.");
    }
}

/// What would be sent, in front of the report window, until closed.
fn preview(owner: &Form, text: &str) {
    let (width, height) = (460, 330);
    let Some(form) = Form::new("What's sent", width, height, Some(owner)) else {
        return;
    };
    form.heading("This is everything in the report", 0, 16);
    let style = WS_TABSTOP | WS_VSCROLL | (ES_MULTILINE | ES_READONLY) as u32;
    let text = text.replace('\n', "\r\n");
    form.add("EDIT", &text, style, 0, EDGE, 48, width - EDGE, height - 52);
    form.button("Close", CLOSE);
    form.run(|_| true);
}

/// Returns whether it was sent or waits to be.
fn submit(body: &[u8], thanks: &str) -> bool {
    let out = send::outbox();
    let queued = out.add(body, wearwarden_core::recorder::now());
    let refused = send::flush();
    let Ok(report) = queued else {
        dialog::info(
            "The report could not be sent",
            "It could not be saved first. The disk may be full.",
        );
        return false;
    };
    if !report.exists() {
        // The background loop may have sent it, and been refused, just before.
        let kept = report.file_name().map(|n| out.folder().join("rejected").join(n));
        if refused.contains(&report) || kept.is_some_and(|p| p.exists()) {
            dialog::info(
                "The report was refused",
                "This version of WearWarden may be too old to send it.",
            );
            return false;
        }
        dialog::info("Report sent", thanks);
        return true;
    }
    if dialog::confirm(
        "The report could not be sent now",
        "It is saved and will be tried again by itself.",
        "Open its folder",
        "Close",
    ) {
        dialog::open(&out.folder().to_string_lossy());
    }
    true
}
