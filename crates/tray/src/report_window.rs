//! "Report a problem": one optional box and one button.
use crate::{dialog, send};
use std::{cell::Cell, mem, ptr};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    Graphics::Gdi::{CreateFontIndirectW, DeleteObject, COLOR_BTNFACE},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::{GetDpiForSystem, SystemParametersInfoForDpi},
        Input::KeyboardAndMouse::SetFocus,
        WindowsAndMessaging::*,
    },
};

const SEND: usize = 1;
const PREVIEW: usize = 3;

thread_local! {
    /// The button pressed, read by the loop below.
    static PRESSED: Cell<usize> = const { Cell::new(0) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_COMMAND if matches!(w & 0xffff, SEND | PREVIEW) => PRESSED.set(w & 0xffff),
        // Escape arrives as IDCANCEL.
        WM_COMMAND if w & 0xffff == IDCANCEL as usize => PRESSED.set(IDCANCEL as usize),
        WM_CLOSE => PRESSED.set(IDCANCEL as usize),
        _ => return unsafe { DefWindowProcW(window, message, w, l) },
    }
    0
}

/// Show the window until it is sent or closed.
pub fn show() {
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let class = wide("WearWardenReport");
        let mut info: WNDCLASSW = mem::zeroed();
        info.lpfnWndProc = Some(procedure);
        info.hInstance = instance;
        info.lpszClassName = class.as_ptr();
        info.hbrBackground = (COLOR_BTNFACE + 1) as usize as _;
        info.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
        RegisterClassW(&info); // fails harmlessly the second time

        let dpi = GetDpiForSystem();
        let at = |v: i32| v * dpi as i32 / 96;
        let mut metrics: NONCLIENTMETRICSW = mem::zeroed();
        metrics.cbSize = mem::size_of::<NONCLIENTMETRICSW>() as u32;
        SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS,
            metrics.cbSize,
            (&raw mut metrics).cast(),
            0,
            dpi,
        );
        let font = CreateFontIndirectW(&metrics.lfMessageFont);

        let (width, height) = (at(440), at(280));
        let window = CreateWindowExW(
            WS_EX_DLGMODALFRAME | WS_EX_TOPMOST,
            class.as_ptr(),
            wide("Report a problem").as_ptr(),
            WS_CAPTION | WS_SYSMENU,
            (GetSystemMetrics(SM_CXSCREEN) - width) / 2,
            (GetSystemMetrics(SM_CYSCREEN) - height) / 2,
            width,
            height,
            ptr::null_mut(),
            ptr::null_mut(),
            instance,
            ptr::null(),
        );
        if window.is_null() {
            return;
        }
        let child = |kind: &str, text: &str, style: u32, id: usize, x, y, w, h| {
            let handle = CreateWindowExW(
                if kind == "EDIT" { WS_EX_CLIENTEDGE } else { 0 },
                wide(kind).as_ptr(),
                wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                at(x),
                at(y),
                at(w),
                at(h),
                window,
                id as _,
                instance,
                ptr::null(),
            );
            SendMessageW(handle, WM_SETFONT, font as usize, 1);
            handle
        };
        child("STATIC", "What went wrong? (optional)", 0, 0, 12, 10, 400, 20);
        let edit = child(
            "EDIT",
            "",
            WS_TABSTOP | WS_VSCROLL | (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32,
            0,
            12,
            34,
            400,
            110,
        );
        SendMessageW(edit, 0x00C5 /* EM_SETLIMITTEXT */, 2000, 0);
        child(
            "STATIC",
            "Your version, Windows build and recent error codes are included. \
             No file paths or program names.",
            0,
            0,
            12,
            152,
            400,
            36,
        );
        let button = WS_TABSTOP | BS_PUSHBUTTON as u32;
        child("BUTTON", "See what's sent", button, PREVIEW, 12, 196, 130, 30);
        child(
            "BUTTON",
            "Send report",
            WS_TABSTOP | BS_DEFPUSHBUTTON as u32,
            SEND,
            282,
            196,
            130,
            30,
        );
        PRESSED.set(0);
        ShowWindow(window, SW_SHOW);
        SetForegroundWindow(window);
        SetFocus(edit);

        let text = || {
            let mut buffer = vec![0u16; 2001];
            let n = GetWindowTextW(edit, buffer.as_mut_ptr(), buffer.len() as i32);
            String::from_utf16_lossy(&buffer[..n.max(0) as usize])
        };
        let mut message: MSG = mem::zeroed();
        while GetMessageW(&mut message, ptr::null_mut(), 0, 0) > 0 {
            if IsDialogMessageW(window, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            match PRESSED.replace(0) {
                0 => {}
                PREVIEW => dialog::info(&String::from_utf8_lossy(&send::manual(&text()))),
                SEND => {
                    let body = send::manual(&text());
                    DestroyWindow(window);
                    submit(&body);
                    break;
                }
                _ => {
                    DestroyWindow(window);
                    break;
                }
            }
        }
        DeleteObject(font);
    }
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
            dialog::info("Report sent. Thank you.");
            return;
        }
    }
    let question = "The report could not be sent now. It is saved and will be tried again.\n\n\
                    Open the folder that holds it?";
    if dialog::confirm(question) {
        dialog::open(&out.folder().to_string_lossy());
    }
}
