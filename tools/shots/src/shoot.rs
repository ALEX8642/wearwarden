use crate::{about, app, client, dialog, report_window, settings};
use std::{
    fs, mem,
    path::{Path, PathBuf},
    ptr,
    sync::{atomic::Ordering, Mutex},
    thread,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    Storage::Xps::PrintWindow,
    System::{StationsAndDesktops::*, Threading::GetCurrentProcessId},
    UI::WindowsAndMessaging::*,
};

const WAIT: Duration = Duration::from_millis(1000);

unsafe extern "system" fn ours(window: HWND, found: LPARAM) -> i32 {
    unsafe {
        let mut process = 0;
        GetWindowThreadProcessId(window, &mut process);
        if process == GetCurrentProcessId() && IsWindowVisible(window) != 0 {
            (*(found as *mut Vec<HWND>)).push(window);
        }
    }
    1
}

/// Our visible windows, front first.
fn windows(desktop: HDESK) -> Vec<HWND> {
    let mut found: Vec<HWND> = Vec::new();
    unsafe { EnumDesktopWindows(desktop, Some(ours), (&raw mut found) as LPARAM) };
    found
}

fn save(window: HWND, to: &Path) {
    unsafe {
        let mut r: RECT = mem::zeroed();
        GetWindowRect(window, &mut r);
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let dc = CreateCompatibleDC(ptr::null_mut());
        let mut info: BITMAPINFO = mem::zeroed();
        info.bmiHeader.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = w;
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        let mut bits = ptr::null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        SelectObject(dc, bitmap as _);
        PrintWindow(window, dc, 2 /* PW_RENDERFULLCONTENT */);
        GdiFlush();
        let pixels = std::slice::from_raw_parts(bits as *const u32, (w * h) as usize);
        let rgb: Vec<u8> = pixels
            .iter()
            .flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8])
            .collect();
        // Windows 11 leaves a see-through border at the sides and bottom, black in the picture.
        let side = (0..w)
            .take_while(|x| rgb[((h / 2 * w + x) * 3) as usize..][..3] == [0, 0, 0])
            .count() as i32;
        let (cw, ch) = (w - 2 * side, h - side);
        let rgb: Vec<u8> = (0..ch)
            .flat_map(|y| rgb[((y * w + side) * 3) as usize..][..(cw * 3) as usize].to_vec())
            .collect();
        let (w, h) = (cw, ch);
        let mut encoder = png::Encoder::new(fs::File::create(to).unwrap(), w as u32, h as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.write_header().unwrap().write_image_data(&rgb).unwrap();
        DeleteObject(bitmap as _);
        DeleteDC(dc);
    }
}

pub fn run() {
    let folder = PathBuf::from(std::env::args().nth(1).expect("usage: shots <folder>"));
    fs::create_dir_all(&folder).unwrap();
    // Settings and reports of this run stay away from the user's own.
    std::env::set_var("APPDATA", folder.join("appdata"));
    let name: Vec<u16> = "wearwarden-shots".encode_utf16().chain([0]).collect();
    let desktop = unsafe {
        CreateDesktopW(
            name.as_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            0x1000_0000, /* GENERIC_ALL */
            ptr::null(),
        )
    };
    assert!(!desktop.is_null());
    assert_ne!(unsafe { SetThreadDesktop(desktop) }, 0);
    let desk = desktop as usize;

    // Runs `show`, pressing `press` in it first if given, and saves the front window.
    let shot = |name: &str, press: Option<(u32, usize)>, show: &dyn Fn()| {
        let to = folder.join(format!("{name}.png"));
        let label = name.to_string();
        let watcher = thread::spawn(move || {
            let desktop = desk as HDESK;
            thread::sleep(WAIT);
            if let (Some((how, id)), Some(w)) = (press, windows(desktop).first()) {
                unsafe { PostMessageW(*w, how, id, 0) };
                thread::sleep(WAIT);
            }
            match windows(desktop).first() {
                Some(w) => save(*w, &to),
                None => println!("{label}: no window"),
            }
            // No, Cancel, then the close box, until nothing is left.
            for _ in 0..20 {
                let open = windows(desktop);
                if open.is_empty() {
                    break;
                }
                for (message, id) in [(WM_COMMAND, IDNO), (WM_COMMAND, IDCANCEL), (WM_CLOSE, 0)] {
                    unsafe { PostMessageW(open[0], message, id as usize, 0) };
                }
                thread::sleep(Duration::from_millis(300));
            }
        });
        show();
        watcher.join().unwrap();
        println!("{name}");
    };
    let nothing = |r| client::ask(&r).ok();
    shot("alert", None, &|| {
        dialog::alert(&client::alert(true), nothing, || {})
    });
    shot("alert-unsigned", None, &|| {
        dialog::alert(&client::alert(false), nothing, || {})
    });
    const CLICK: u32 = WM_USER + 102; // TDM_CLICK_BUTTON
    shot("share", Some((CLICK, 103)), &|| {
        dialog::alert(&client::alert(true), nothing, || {})
    });
    shot("send", Some((CLICK, 108)), &|| {
        dialog::alert(&client::alert(true), nothing, || {})
    });
    shot("notice", None, &|| dialog::notice(&client::notice(None)));
    shot("notice-solved", None, &|| {
        dialog::notice(&client::notice(Some("2.5")))
    });
    shot("top", None, &app::show_top);
    shot("status", None, &app::show_status);
    client::DOWN.store(true, Ordering::Relaxed);
    shot("status-down", None, &app::show_status);
    client::DOWN.store(false, Ordering::Relaxed);
    shot("delete", None, &|| {
        dialog::warn(
            "Delete all recorded history?",
            "Sample text for the picture.",
            "Delete",
            "Cancel",
        );
    });
    shot("first-start", None, &|| app::show_running(true));
    shot("consent", None, &|| {
        app::ask_about_reports(&Mutex::new(settings::Settings::default()))
    });
    shot("report", None, &report_window::show);
    shot("whats-sent", Some((WM_COMMAND, 12)), &report_window::show);
    shot("about", None, &about::show);
    println!("done");
}
