//! "About": what this is, exactly which build, how to get in touch, and a heartbeat.
use crate::{dialog, report_window, system};
use std::{
    cell::{Cell, RefCell},
    mem, ptr,
    time::Instant,
};
use wearwarden_core::logo::Logo;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::{GetDpiForSystem, SystemParametersInfoForDpi},
        WindowsAndMessaging::*,
    },
};

const PAGE: &str = "https://github.com/ALEX8642/wearwarden";
const REPORT: usize = 1;
const GITHUB: usize = 3;
const TIMER: usize = 1;
/// Seconds a heartbeat lasts, and while excited by a click.
const BEAT: f32 = 2.6;
const FAST: f32 = 0.8;
const EXCITED_BEATS: u32 = 5;

struct Picture {
    logo: Logo,
    width: i32,
    height: i32,
    /// Where in the current beat it is; `None` keeps the logo still.
    beat: Option<f32>,
    drawn: Instant,
    excited: u32,
}

thread_local! {
    static PICTURE: RefCell<Option<Picture>> = const { RefCell::new(None) };
    static PRESSED: Cell<usize> = const { Cell::new(0) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

impl Picture {
    fn advance(&mut self) {
        let Some(beat) = self.beat else { return };
        let length = if self.excited > 0 { FAST } else { BEAT };
        let next = beat + self.drawn.elapsed().as_secs_f32() / length;
        if next >= 1.0 {
            self.excited = self.excited.saturating_sub(1);
        }
        self.beat = Some(next.fract());
        self.drawn = Instant::now();
    }

    unsafe fn draw(&self, to: HDC) {
        let pixels = self.logo.frame(self.beat);
        unsafe {
            let mut info: BITMAPINFO = mem::zeroed();
            info.bmiHeader.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = self.width;
            info.bmiHeader.biHeight = -self.height; // top row first
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            SetDIBitsToDevice(
                to,
                0,
                0,
                self.width as u32,
                self.height as u32,
                0,
                0,
                0,
                self.height as u32,
                pixels.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
            );
        }
    }
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_COMMAND if matches!(w & 0xffff, REPORT | GITHUB) => PRESSED.set(w & 0xffff),
            // Escape arrives as IDCANCEL.
            WM_COMMAND if w & 0xffff == IDCANCEL as usize => PRESSED.set(IDCANCEL as usize),
            WM_CLOSE => PRESSED.set(IDCANCEL as usize),
            WM_TIMER => PICTURE.with_borrow_mut(|p| {
                if let Some(p) = p {
                    p.advance();
                    let area = RECT {
                        left: 0,
                        top: 0,
                        right: p.width,
                        bottom: p.height,
                    };
                    InvalidateRect(window, &area, 0);
                }
            }),
            WM_LBUTTONDOWN => PICTURE.with_borrow_mut(|p| {
                if let Some(p) = p.as_mut().filter(|p| ((l >> 16) & 0xffff) < p.height as isize) {
                    p.excited = EXCITED_BEATS;
                }
            }),
            WM_PAINT => {
                let mut paint = mem::zeroed();
                let to = BeginPaint(window, &mut paint);
                PICTURE.with_borrow(|p| {
                    if let Some(p) = p {
                        p.draw(to);
                    }
                });
                EndPaint(window, &paint);
            }
            _ => return DefWindowProcW(window, message, w, l),
        }
    }
    0
}

/// Whether the user lets Windows animate things.
fn animations() -> bool {
    let mut on = 1i32;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
    on != 0
}

/// Show the window until it is closed or a button leads elsewhere.
pub fn show() {
    unsafe {
        let instance = GetModuleHandleW(ptr::null());
        let class = wide("WearWardenAbout");
        let mut info: WNDCLASSW = mem::zeroed();
        info.lpfnWndProc = Some(procedure);
        info.hInstance = instance;
        info.lpszClassName = class.as_ptr();
        info.hbrBackground = (COLOR_BTNFACE + 1) as usize as _;
        info.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
        RegisterClassW(&info); // fails harmlessly the second time

        let dpi = GetDpiForSystem();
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
        // Sizes are for a 12 pixel font. The real one grows with the display's scaling and with the
        // user's own text size.
        let at = |v: i32| v * metrics.lfMessageFont.lfHeight.abs().max(12) / 12;
        let mut large = metrics.lfMessageFont;
        large.lfHeight = large.lfHeight * 9 / 5;
        large.lfWeight = FW_SEMIBOLD as i32;
        let title = CreateFontIndirectW(&large);

        let (style, front) = (WS_CAPTION | WS_SYSMENU, WS_EX_DLGMODALFRAME | WS_EX_TOPMOST);
        let mut size = RECT {
            left: 0,
            top: 0,
            right: at(400),
            bottom: at(364),
        };
        AdjustWindowRectEx(&mut size, style, 0, front);
        let (width, height) = (size.right - size.left, size.bottom - size.top);
        let window = CreateWindowExW(
            front,
            class.as_ptr(),
            wide("About WearWarden").as_ptr(),
            style | WS_CLIPCHILDREN,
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
            DeleteObject(font);
            DeleteObject(title);
            return;
        }
        let child = |kind: &str, text: &str, style: u32, id: usize, font: HFONT, x, y, w, h| {
            let handle = CreateWindowExW(
                0,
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
        };
        const CENTRE: u32 = 1; // SS_CENTER and ES_CENTER
        child("STATIC", "WearWarden", CENTRE, 0, title, 10, 160, 380, 32);
        // A read-only edit box, so it can be selected and copied.
        let version = format!(
            "Version {}, build {}, Windows {}",
            env!("CARGO_PKG_VERSION"),
            env!("WEARWARDEN_BUILD"),
            system::windows_build()
        );
        let copyable = CENTRE | WS_TABSTOP | ES_READONLY as u32;
        child("EDIT", &version, copyable, 0, font, 10, 196, 380, 20);
        child(
            "STATIC",
            "Watches for programs that quietly wear out your SSD.",
            CENTRE,
            0,
            font,
            10,
            226,
            380,
            20,
        );
        child(
            "STATIC",
            "Something wrong? Send a report, no account needed.\nIdeas and questions are welcome on GitHub.",
            CENTRE,
            0,
            font,
            10,
            254,
            380,
            40,
        );
        let button = WS_TABSTOP | BS_PUSHBUTTON as u32;
        child(
            "BUTTON",
            "Report a problem",
            button,
            REPORT,
            font,
            60,
            312,
            134,
            30,
        );
        child("BUTTON", "GitHub page", button, GITHUB, font, 206, 312, 134, 30);

        let (width, height) = (at(400), at(146));
        let beat = animations().then_some(0.0);
        PICTURE.set(Some(Picture {
            logo: Logo::new(width as usize, height as usize),
            width,
            height,
            beat,
            drawn: Instant::now(),
            excited: 0,
        }));
        if beat.is_some() {
            SetTimer(window, TIMER, 33, None);
        }
        PRESSED.set(0);
        ShowWindow(window, SW_SHOW);
        SetForegroundWindow(window);
        let mut message: MSG = mem::zeroed();
        while PRESSED.get() == 0 && GetMessageW(&mut message, ptr::null_mut(), 0, 0) > 0 {
            if IsDialogMessageW(window, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        DestroyWindow(window); // and its timer
        PICTURE.set(None);
        DeleteObject(font);
        DeleteObject(title);
        match PRESSED.replace(0) {
            REPORT => report_window::show(),
            GITHUB => dialog::open(PAGE),
            _ => {}
        }
    }
}
