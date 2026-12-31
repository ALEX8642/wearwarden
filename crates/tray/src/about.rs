//! "About": what this is, exactly which build, how to get in touch, and a heartbeat.
use crate::{
    dialog,
    form::{scaled, Form, Scene},
    report_window, system,
};
use std::{mem, time::Instant};
use wearwarden_core::logo::Logo;
use windows_sys::Win32::{Graphics::Gdi::*, UI::WindowsAndMessaging::*};

const PAGE: &str = "https://github.com/ALEX8642/wearwarden";
const REPORT: usize = 11;
const GITHUB: usize = 12;
const WIDTH: i32 = 400;
/// Seconds a heartbeat lasts, and while excited by a click.
const BEAT: f32 = 2.6;
const FAST: f32 = 0.8;
const EXCITED_BEATS: u32 = 5;

struct Heart {
    logo: Logo,
    width: i32,
    height: i32,
    /// Where in the current beat it is; `None` keeps the logo still.
    beat: Option<f32>,
    drawn: Instant,
    excited: u32,
}

impl Scene for Heart {
    unsafe fn paint(&self, to: HDC) {
        let pixels = self.logo.frame(self.beat);
        unsafe {
            let mut info: BITMAPINFO = mem::zeroed();
            info.bmiHeader.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = self.width;
            info.bmiHeader.biHeight = -self.height; // top row first
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let (w, h) = (self.width as u32, self.height as u32);
            let bits = pixels.as_ptr().cast();
            SetDIBitsToDevice(to, 0, 0, w, h, 0, 0, 0, h, bits, &info, DIB_RGB_COLORS);
        }
    }

    fn tick(&mut self) -> i32 {
        let length = if self.excited > 0 { FAST } else { BEAT };
        let next = self.beat.unwrap_or(0.0) + self.drawn.elapsed().as_secs_f32() / length;
        if next >= 1.0 {
            self.excited = self.excited.saturating_sub(1);
        }
        self.beat = Some(next.fract());
        self.drawn = Instant::now();
        self.height
    }

    fn click(&mut self, y: i32) {
        if y < self.height {
            self.excited = EXCITED_BEATS;
        }
    }

    fn moves(&self) -> bool {
        self.beat.is_some()
    }
}

/// Whether the user lets Windows animate things.
fn animations() -> bool {
    let mut on = 1i32;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
    on != 0
}

/// Show the window until it is closed or a button leads elsewhere.
pub fn show() {
    let Some(form) = Form::new("About WearWarden", WIDTH, 300, None) else {
        return;
    };
    let (width, height) = (scaled(WIDTH), scaled(146));
    form.scene(Heart {
        logo: Logo::new(width as usize, height as usize),
        width,
        height,
        beat: animations().then_some(0.0),
        drawn: Instant::now(),
        excited: 0,
    });
    const CENTRE: u32 = 1; // SS_CENTER and ES_CENTER
    let line = |kind: &str, text: &str, style: u32, y, h| {
        form.add(kind, text, CENTRE | style, 0, 10, y, WIDTH - 20, h);
    };
    form.heading("WearWarden", CENTRE, 162);
    // A read-only edit box, so it can be selected and copied.
    let version = format!(
        "Version {}, build {}, Windows {}",
        env!("CARGO_PKG_VERSION"),
        env!("WEARWARDEN_BUILD"),
        system::windows_build()
    );
    line("EDIT", &version, ES_READONLY as u32, 190, 20);
    line(
        "STATIC",
        "Watches for programs that quietly wear out your SSD.",
        0,
        220,
        20,
    );
    line(
        "STATIC",
        "Something wrong? Send a report, no account needed.\nIdeas and questions are welcome on GitHub.",
        0,
        248,
        40,
    );
    form.button("Report a problem", REPORT);
    form.button("GitHub page", GITHUB);
    let mut chosen = 0;
    form.run(|id| {
        chosen = id;
        false
    });
    drop(form);
    match chosen {
        REPORT => report_window::show(),
        GITHUB => {
            dialog::open(PAGE);
        }
        _ => {}
    }
}
