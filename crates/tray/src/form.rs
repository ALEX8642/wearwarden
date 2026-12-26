//! The look shared by the tray's own windows: a white page with a heading, and a strip of buttons
//! below, sized from the user's font.
use std::{
    cell::{Cell, RefCell},
    mem, ptr,
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::SetWindowTheme,
        HiDpi::{GetDpiForSystem, SystemParametersInfoForDpi},
        Input::KeyboardAndMouse::EnableWindow,
        WindowsAndMessaging::*,
    },
};

pub const CLOSE: usize = IDCANCEL as usize;
/// Height of the button strip, and the margin around everything.
const STRIP: i32 = 52;
pub const EDGE: i32 = 16;
const BUTTON: i32 = 124;
const HEADING: usize = 900;
const TIMER: usize = 1;

/// Something painted on the page behind its text.
pub trait Scene {
    /// # Safety
    /// `to` must be a device context being painted.
    unsafe fn paint(&self, to: HDC);
    /// Called about 30 times a second if `moves`. Returns how much of the top to paint again.
    fn tick(&mut self) -> i32 {
        0
    }
    fn click(&mut self, _y: i32) {}
    fn moves(&self) -> bool {
        false
    }
}

struct Page {
    window: HWND,
    strip: i32,
    scene: Option<Box<dyn Scene>>,
}

thread_local! {
    /// Open windows, the front one last. Only one takes input at a time.
    static PAGES: RefCell<Vec<Page>> = const { RefCell::new(Vec::new()) };
    static PRESSED: Cell<usize> = const { Cell::new(0) };
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// The shield, from the same picture as the installer's.
pub fn shield(pixels: i32) -> HICON {
    let png = include_bytes!("../../../assets/icon-256.png");
    unsafe { CreateIconFromResourceEx(png.as_ptr(), png.len() as u32, 1, 0x0003_0000, pixels, pixels, 0) }
}

fn with_scene(window: HWND, act: impl FnOnce(&mut Page)) {
    PAGES.with_borrow_mut(|pages| {
        if let Some(page) = pages.iter_mut().find(|p| p.window == window) {
            act(page);
        }
    });
}

unsafe extern "system" fn procedure(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match message {
            // Buttons only: edit boxes send this too, with a notification code.
            WM_COMMAND if w >> 16 == 0 && w & 0xffff != 0 => PRESSED.set(w & 0xffff),
            WM_CLOSE => PRESSED.set(CLOSE),
            WM_CTLCOLORSTATIC => {
                let normal = GetSysColor(COLOR_WINDOW) == 0x00ff_ffff;
                if normal && GetDlgCtrlID(l as HWND) == HEADING as i32 {
                    SetTextColor(w as HDC, 0x0099_3300); // the blue Windows gives dialog headings
                }
                SetBkMode(w as HDC, TRANSPARENT as i32);
                return GetSysColorBrush(COLOR_WINDOW) as LRESULT;
            }
            WM_CTLCOLORBTN => return GetSysColorBrush(COLOR_BTNFACE) as LRESULT,
            WM_TIMER => with_scene(window, |page| {
                let top = page.scene.as_mut().map_or(0, |s| s.tick());
                let mut area: RECT = mem::zeroed();
                GetClientRect(window, &mut area);
                area.bottom = top;
                InvalidateRect(window, &area, 0);
            }),
            WM_LBUTTONDOWN => with_scene(window, |page| {
                if let Some(scene) = &mut page.scene {
                    scene.click((l >> 16) as i16 as i32);
                }
            }),
            WM_PAINT => {
                let mut paint = mem::zeroed();
                let to = BeginPaint(window, &mut paint);
                with_scene(window, |page| {
                    let mut strip: RECT = mem::zeroed();
                    GetClientRect(window, &mut strip);
                    strip.top = strip.bottom - page.strip;
                    FillRect(to, &strip, GetSysColorBrush(COLOR_BTNFACE));
                    if let Some(scene) = &page.scene {
                        scene.paint(to);
                    }
                });
                EndPaint(window, &paint);
            }
            _ => return DefWindowProcW(window, message, w, l),
        }
    }
    0
}

pub struct Form {
    window: HWND,
    owner: HWND,
    font: HFONT,
    large: HFONT,
    icons: [HICON; 2],
    /// Height of the user's message font; sizes here are for one of 12 pixels.
    text: i32,
    width: i32,
    height: i32,
    buttons: Cell<i32>,
}

/// `v` at the size the user's font calls for.
pub fn scaled(v: i32) -> i32 {
    v * message_font().lfHeight.abs().max(12) / 12
}

fn message_font() -> LOGFONTW {
    unsafe {
        let mut metrics: NONCLIENTMETRICSW = mem::zeroed();
        metrics.cbSize = mem::size_of::<NONCLIENTMETRICSW>() as u32;
        SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS,
            metrics.cbSize,
            (&raw mut metrics).cast(),
            0,
            GetDpiForSystem(),
        );
        metrics.lfMessageFont
    }
}

impl Form {
    /// A window with a page of `width` by `height`, not counting the button strip. It stays
    /// hidden until `run`.
    pub fn new(title: &str, width: i32, height: i32, owner: Option<&Form>) -> Option<Self> {
        unsafe {
            let instance = GetModuleHandleW(ptr::null());
            let class = wide("WearWardenForm");
            let mut info: WNDCLASSW = mem::zeroed();
            info.lpfnWndProc = Some(procedure);
            info.hInstance = instance;
            info.lpszClassName = class.as_ptr();
            info.hbrBackground = (COLOR_WINDOW + 1) as usize as _;
            info.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
            RegisterClassW(&info); // fails harmlessly the second time

            let font = message_font();
            let mut large = font;
            large.lfHeight = large.lfHeight * 4 / 3;
            let text = font.lfHeight.abs().max(12);
            let at = |v: i32| v * text / 12;
            let style = WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
            let mut size = RECT {
                left: 0,
                top: 0,
                right: at(width),
                bottom: at(height + STRIP),
            };
            AdjustWindowRectEx(&mut size, style, 0, WS_EX_TOPMOST);
            let (w, h) = (size.right - size.left, size.bottom - size.top);
            let owner = owner.map_or(ptr::null_mut(), |o| o.window);
            let window = CreateWindowExW(
                WS_EX_TOPMOST,
                class.as_ptr(),
                wide(title).as_ptr(),
                style,
                (GetSystemMetrics(SM_CXSCREEN) - w) / 2,
                (GetSystemMetrics(SM_CYSCREEN) - h) / 2,
                w,
                h,
                owner,
                ptr::null_mut(),
                instance,
                ptr::null(),
            );
            if window.is_null() {
                return None;
            }
            let icons = [
                shield(GetSystemMetrics(SM_CXSMICON)),
                shield(GetSystemMetrics(SM_CXICON)),
            ];
            SendMessageW(window, WM_SETICON, ICON_SMALL as usize, icons[0] as isize);
            SendMessageW(window, WM_SETICON, ICON_BIG as usize, icons[1] as isize);
            PAGES.with_borrow_mut(|pages| {
                pages.push(Page {
                    window,
                    strip: at(STRIP),
                    scene: None,
                });
            });
            Some(Self {
                window,
                owner,
                font: CreateFontIndirectW(&font),
                large: CreateFontIndirectW(&large),
                icons,
                text,
                width,
                height,
                buttons: Cell::new(0),
            })
        }
    }

    pub fn scene(&self, scene: impl Scene + 'static) {
        if scene.moves() {
            unsafe { SetTimer(self.window, TIMER, 33, None) };
        }
        with_scene(self.window, |page| page.scene = Some(Box::new(scene)));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add(&self, kind: &str, text: &str, style: u32, id: usize, x: i32, y: i32, w: i32, h: i32) -> HWND {
        let at = |v: i32| v * self.text / 12;
        unsafe {
            let control = CreateWindowExW(
                0,
                wide(kind).as_ptr(),
                wide(text).as_ptr(),
                WS_CHILD | WS_VISIBLE | style,
                at(x),
                at(y),
                at(w),
                at(h),
                self.window,
                id as _,
                GetModuleHandleW(ptr::null()),
                ptr::null(),
            );
            let font = if id == HEADING { self.large } else { self.font };
            SendMessageW(control, WM_SETFONT, font as usize, 1);
            if kind == "EDIT" {
                SetWindowTheme(control, wide("Explorer").as_ptr(), ptr::null());
            }
            control
        }
    }

    pub fn heading(&self, text: &str, style: u32, y: i32) {
        self.add("STATIC", text, style, HEADING, EDGE, y, self.width - 2 * EDGE, 24);
    }

    /// Buttons fill the strip from the right. The first is the one Enter presses.
    pub fn button(&self, text: &str, id: usize) {
        let n = self.buttons.replace(self.buttons.get() + 1);
        let kind = if n == 0 { BS_DEFPUSHBUTTON } else { BS_PUSHBUTTON };
        let x = self.width - EDGE - BUTTON - n * (BUTTON + 8);
        self.add(
            "BUTTON",
            text,
            WS_TABSTOP | kind as u32,
            id,
            x,
            self.height + 12,
            BUTTON,
            28,
        );
    }

    /// Show the window until `pressed` returns false for a button, or it is closed.
    pub fn run(&self, mut pressed: impl FnMut(usize) -> bool) {
        unsafe {
            if !self.owner.is_null() {
                EnableWindow(self.owner, 0);
            }
            PRESSED.set(0);
            ShowWindow(self.window, SW_SHOW);
            SetForegroundWindow(self.window);
            let mut message: MSG = mem::zeroed();
            while GetMessageW(&mut message, ptr::null_mut(), 0, 0) > 0 {
                if IsDialogMessageW(self.window, &message) == 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
                match PRESSED.replace(0) {
                    0 => {}
                    CLOSE => break,
                    id if !pressed(id) => break,
                    _ => {}
                }
            }
        }
    }
}

impl Drop for Form {
    fn drop(&mut self) {
        unsafe {
            // Enabled first, or Windows hands the focus to some other program.
            if !self.owner.is_null() {
                EnableWindow(self.owner, 1);
            }
            DestroyWindow(self.window); // and its timer
            PAGES.with_borrow_mut(|pages| pages.retain(|p| p.window != self.window));
            DeleteObject(self.font);
            DeleteObject(self.large);
            for icon in self.icons {
                DestroyIcon(icon);
            }
        }
    }
}
