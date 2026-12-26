//! "Report a problem": one optional box and one button.
use crate::{
    dialog,
    form::{Form, CLOSE, EDGE},
    send,
};
use wearwarden_core::present::preview_text;
use windows_sys::Win32::UI::{Input::KeyboardAndMouse::SetFocus, WindowsAndMessaging::*};

const SEND: usize = 11;
const PREVIEW: usize = 12;
const WIDTH: i32 = 440;
const EM_SETLIMITTEXT: u32 = 0xC5;

/// Show the window until it is sent or closed.
pub fn show() {
    let Some(form) = Form::new("Report a problem", WIDTH, 232, None) else {
        return;
    };
    let inside = WIDTH - 2 * EDGE;
    form.heading("What went wrong?", 0, 16);
    let box_style = WS_BORDER | WS_TABSTOP | (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32;
    let edit = form.add("EDIT", "", box_style, 0, EDGE, 48, inside, 118);
    unsafe { SendMessageW(edit, EM_SETLIMITTEXT, 2000, 0) };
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
    let text = || {
        let mut buffer = vec![0u16; 2001];
        let n = unsafe { GetWindowTextW(edit, buffer.as_mut_ptr(), buffer.len() as i32) };
        String::from_utf16_lossy(&buffer[..n.max(0) as usize])
    };
    unsafe { SetFocus(edit) };
    let mut body = None;
    form.run(|id| {
        if id == PREVIEW {
            preview(&form, &preview_text(&send::manual(&text())));
            unsafe { SetFocus(edit) };
            return true;
        }
        body = Some(send::manual(&text()));
        false
    });
    drop(form);
    if let Some(body) = body {
        submit(&body);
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

fn submit(body: &[u8]) {
    let out = send::outbox();
    let queued = out.add(body, wearwarden_core::recorder::now());
    if queued.is_ok() && send::flush() && queued.as_ref().is_ok_and(|p| !p.exists()) {
        // Gone from the queue: it was accepted or refused.
        let sent = queued
            .ok()
            .and_then(|p| Some(out.folder().join("sent").join(p.file_name()?)));
        if sent.is_some_and(|p| p.exists()) {
            dialog::info("Report sent", "Thank you. It helps fix WearWarden.");
            return;
        }
    }
    let later = "It is saved and will be tried again by itself.";
    if dialog::confirm(
        "The report could not be sent now",
        later,
        "Open its folder",
        "Close",
    ) {
        dialog::open(&out.folder().to_string_lossy());
    }
}
